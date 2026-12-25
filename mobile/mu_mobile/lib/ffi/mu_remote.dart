import 'dart:convert';
import 'dart:ffi';
import 'dart:io';
import 'dart:typed_data';

import 'package:ffi/ffi.dart';

import '../state/app_version.dart';
import '../transport/transport.dart';

// FFI surface: see "FFI surface" in mobile/PROTOCOL.md.

/// The native ABI this binding was written for (`mu_remote_abi_version()`).
const int kExpectedMuAbi = 2;

/// The loaded native library speaks another ABI (or is too old to report one). Not retryable:
/// the UI shows [message]; [failure] is `kind: internal, code: abi_mismatch`.
class MuAbiMismatch implements Exception {
  MuAbiMismatch(this.actual) : expected = kExpectedMuAbi;
  final int actual, expected;

  String get message =>
      "This app build doesn't match its native library (ABI $actual, expected $expected). Reinstall the app.";
  ConnectFailure get failure =>
      ConnectFailure(kind: 'internal', code: 'abi_mismatch', error: message, retryable: false);

  @override
  String toString() => message;
}

/// Throws [MuAbiMismatch] unless [actual] is [kExpectedMuAbi] (exposed for tests).
void checkMuAbi(int actual) {
  if (actual != kExpectedMuAbi) throw MuAbiMismatch(actual);
}

typedef _ConnectV2Native = Pointer<Utf8> Function(
  Pointer<Utf8> ticket,
  Pointer<Utf8> deviceName,
  Pointer<Utf8> keyDir,
  Pointer<Utf8> appVersion,
  Pointer<Utf8> capsJson,
);
typedef _ConnectV2Dart = Pointer<Utf8> Function(
  Pointer<Utf8> ticket,
  Pointer<Utf8> deviceName,
  Pointer<Utf8> keyDir,
  Pointer<Utf8> appVersion,
  Pointer<Utf8> capsJson,
);

typedef _SendNative = Pointer<Utf8> Function(Pointer<Utf8> jsonCmd);
typedef _SendDart = Pointer<Utf8> Function(Pointer<Utf8> jsonCmd);

typedef _PollNative = Pointer<Utf8> Function();
typedef _PollDart = Pointer<Utf8> Function();

typedef _DisconnectNative = Void Function();
typedef _DisconnectDart = void Function();

typedef _FreeNative = Void Function(Pointer<Utf8> ptr);
typedef _FreeDart = void Function(Pointer<Utf8> ptr);

typedef _AbiNative = Uint32 Function();
typedef _AbiDart = int Function();

/// Thin, zero-codegen `dart:ffi` bridge to `libmu_remote_ffi.so` (pure Rust Iroh 1.6 QUIC client).
///
/// Event stream: every event is a JSON map carrying `conn` (connection attempt id). Terminal
/// status events carry `kind` (`auth|network|timeout|stale|protocol|internal`) and `retryable`;
/// on `kind == 'auth'` the app must stop retrying and ask the user to re-pair.
///
/// The client has no poll loop of its own: `FfiTransport` calls [pollRaw]/[pollBytes] and [sendRaw].
class MuRemoteClient {
  MuRemoteClient._(DynamicLibrary lib)
      : _connect = lib.lookupFunction<_ConnectV2Native, _ConnectV2Dart>('mu_remote_connect_v2'),
        _send = lib.lookupFunction<_SendNative, _SendDart>('mu_remote_send'),
        _poll = lib.lookupFunction<_PollNative, _PollDart>('mu_remote_poll_event'),
        _disconnect = lib.lookupFunction<_DisconnectNative, _DisconnectDart>('mu_remote_disconnect'),
        _free = lib.lookupFunction<_FreeNative, _FreeDart>('mu_remote_free_string');

  /// Loads the library and checks its ABI. Throws [MuAbiMismatch] on a wrong/missing version.
  factory MuRemoteClient.load() {
    final DynamicLibrary lib = Platform.isAndroid
        ? DynamicLibrary.open('libmu_remote_ffi.so')
        : Platform.isWindows
            ? DynamicLibrary.open('mu_remote_ffi.dll')
            : DynamicLibrary.process();
    var abi = 0;
    try {
      abi = lib.lookupFunction<_AbiNative, _AbiDart>('mu_remote_abi_version')();
    } catch (_) {
      abi = 0; // symbol missing: an older library
    }
    checkMuAbi(abi);
    return MuRemoteClient._(lib);
  }

  final _ConnectV2Dart _connect;
  final _SendDart _send;
  final _PollDart _poll;
  final _DisconnectDart _disconnect;
  final _FreeDart _free;

  int _conn = 0;

  /// Connection attempt id of the latest `connect()` (0 before the first call).
  int get conn => _conn;

  /// Last connect failure details (`kind`, `code`, `error`) when `connect()` returned non-null.
  Map<String, dynamic>? lastConnectError;

  /// [lastConnectError] classified (null after a successful start).
  ConnectFailure? get lastConnectFailure {
    final e = lastConnectError;
    return e == null ? null : ConnectFailure.fromJson(e);
  }

  /// Takes ownership of a Rust-allocated string: copies it into Dart and frees the native copy.
  String _take(Pointer<Utf8> ptr) {
    try {
      return ptr.toDartString();
    } finally {
      _free(ptr);
    }
  }

  /// Starts a connection. Returns null when the attempt was started, otherwise an error message
  /// (details in [lastConnectError] / [lastConnectFailure]).
  String? connect({
    required String ticket,
    required String deviceName,
    required String keyDir,
    String appVersion = kAppVersion,
    List<String> caps = const <String>[],
  }) {
    lastConnectError = null;
    final tPtr = ticket.toNativeUtf8();
    final dPtr = deviceName.toNativeUtf8();
    final kPtr = keyDir.toNativeUtf8();
    final vPtr = appVersion.toNativeUtf8();
    final cPtr = jsonEncode(caps).toNativeUtf8();
    try {
      final resPtr = _connect(tPtr, dPtr, kPtr, vPtr, cPtr);
      if (resPtr == nullptr) {
        lastConnectError = <String, dynamic>{
          'kind': 'internal',
          'code': 'no_result',
          'error': 'Native transport returned no result',
        };
        return 'Native transport returned no result';
      }
      Map<String, dynamic> res;
      try {
        final decoded = jsonDecode(_take(resPtr));
        res = decoded is Map<String, dynamic> ? decoded : <String, dynamic>{};
      } catch (_) {
        res = <String, dynamic>{};
      }
      final c = res['conn'];
      if (c is int) _conn = c;
      if (res['ok'] == true) return null;
      // The failure is also queued as a status event; FfiTransport keeps polling so it is seen.
      lastConnectError = res;
      return (res['error'] as String?) ?? 'Connection failed';
    } finally {
      malloc.free(tPtr);
      malloc.free(dPtr);
      malloc.free(kPtr);
      malloc.free(vPtr);
      malloc.free(cPtr);
    }
  }

  /// Extracts the error code from a `{"ok":false,"error":code}` string returned by the native send.
  String _sendRaw(String payload) {
    final ptr = payload.toNativeUtf8();
    try {
      final errPtr = _send(ptr);
      if (errPtr == nullptr) return '';
      final raw = _take(errPtr);
      try {
        final decoded = jsonDecode(raw);
        if (decoded is Map<String, dynamic> && decoded['error'] is String) {
          return decoded['error'] as String;
        }
      } catch (_) {}
      return raw;
    } finally {
      malloc.free(ptr);
    }
  }

  /// One undecoded event line or null when the queue is empty.
  String? pollRaw() {
    final ptr = _poll();
    if (ptr == nullptr) return null;
    return _take(ptr);
  }

  /// Like [pollRaw] but returns the UTF-8 bytes without decoding them on the calling isolate
  /// (a snapshot can be ~1.5 MB): one memcpy, then the caller decodes wherever it likes.
  Uint8List? pollBytes() {
    final ptr = _poll();
    if (ptr == nullptr) return null;
    try {
      final len = ptr.length; // strlen
      return Uint8List.fromList(ptr.cast<Uint8>().asTypedList(len));
    } finally {
      _free(ptr);
    }
  }

  /// Sends an already-encoded command line. Returns null on success, else the native error code.
  String? sendRaw(String payload) {
    final err = _sendRaw(payload);
    return err.isEmpty ? null : err;
  }

  void disconnect() => _disconnect();

  void dispose() => disconnect();
}
