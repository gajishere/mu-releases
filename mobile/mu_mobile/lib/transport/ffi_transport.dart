import 'dart:async';
import 'dart:convert';
import 'dart:isolate';
import 'dart:typed_data';

import '../ffi/mu_remote.dart';
import '../protocol/protocol.dart';
import 'scheduler.dart';
import 'transport.dart';

/// The native surface `FfiTransport` needs (seam for tests; see [MuRemoteBinding]).
abstract class MuBinding {
  /// Connection attempt id of the latest [connect] (0 before the first).
  int get conn;

  /// Null when the attempt started, else an error message.
  String? connect(ConnectParams p);

  /// Sends one encoded command line. Null on success, else an error code
  /// (`too_large|not_connected|invalid_json|busy|closed`).
  String? send(String payload);

  /// One undecoded event line, or null when the queue is empty.
  String? pollRaw();

  /// Cancels and purges; no events follow.
  void disconnect();
}

/// Optional [MuBinding] capability: classified details of the last synchronous connect failure.
abstract interface class MuConnectDiagnostics {
  ConnectFailure? get lastConnectFailure;
}

/// Optional [MuBinding] capability: events as raw UTF-8 bytes, so a big snapshot is never
/// UTF-8-decoded on the UI isolate.
abstract interface class MuBytesBinding {
  Uint8List? pollBytes();
}

/// [MuBinding] over the real `dart:ffi` client (its own poll loop is not used).
class MuRemoteBinding implements MuBinding, MuConnectDiagnostics, MuBytesBinding {
  MuRemoteBinding(this.client);
  final MuRemoteClient client;

  @override
  int get conn => client.conn;

  @override
  String? connect(ConnectParams p) => client.connect(
        ticket: p.ticket,
        deviceName: p.deviceName,
        keyDir: p.keyDir,
        appVersion: p.appVersion,
        caps: p.caps,
      );

  @override
  ConnectFailure? get lastConnectFailure => client.lastConnectFailure;

  @override
  String? send(String payload) => client.sendRaw(payload);

  @override
  String? pollRaw() => client.pollRaw();

  @override
  Uint8List? pollBytes() => client.pollBytes();

  @override
  void disconnect() => client.disconnect();
}

typedef BigJsonDecoder = Future<Object?> Function(String raw);

/// Decodes UTF-8 JSON bytes off the calling isolate.
typedef BigBytesDecoder = Future<Object?> Function(Uint8List raw);

/// Transport over the Rust FFI: own poll loop, replies correlated by id, large lines decoded
/// off the UI isolate (order preserved), events of older connections ignored.
class FfiTransport implements MuTransport, ConnectDiagnostics {
  FfiTransport(
    this._binding, {
    MuScheduler scheduler = const SystemScheduler(),
    this.pollInterval = const Duration(milliseconds: 50),
    this.isolateThreshold = 64 * 1024,
    this.maxEventsPerTick = 32,
    BigJsonDecoder? bigDecoder,
    BigBytesDecoder? bigBytesDecoder,
  })  : _scheduler = scheduler,
        _bigDecoder = bigDecoder ?? _isolateDecode,
        _bigBytesDecoder = bigBytesDecoder ?? _isolateDecodeBytes;

  final MuBinding _binding;
  final MuScheduler _scheduler;
  final Duration pollInterval;
  final int isolateThreshold;
  final int maxEventsPerTick;
  final BigJsonDecoder _bigDecoder;
  final BigBytesDecoder _bigBytesDecoder;

  ConnectFailure? _lastFailure;

  @override
  ConnectFailure? get lastConnectFailure => _lastFailure;

  final StreamController<TransportEvent> _events = StreamController<TransportEvent>.broadcast();
  final Map<String, Completer<Reply>> _pending = {};
  Timer? _pollTimer;
  bool _ticking = false;
  bool _disposed = false;
  int _seq = 1;

  /// Bumped on connect/disconnect: work started under an older generation is discarded.
  int _gen = 0;

  static Future<Object?> _isolateDecode(String raw) => Isolate.run(() => jsonDecode(raw));

  /// UTF-8 decode + JSON decode both happen in the worker isolate; the bytes move without a copy.
  static Future<Object?> _isolateDecodeBytes(Uint8List raw) {
    final t = TransferableTypedData.fromList([raw]);
    return Isolate.run(() => jsonDecode(utf8.decode(t.materialize().asUint8List())));
  }

  @override
  Stream<TransportEvent> get events => _events.stream;

  @override
  Future<String?> connect(ConnectParams params) async {
    _gen++;
    _failPending('disconnected');
    _lastFailure = null;
    final err = _binding.connect(params);
    if (err != null) {
      final b = _binding;
      _lastFailure = (b is MuConnectDiagnostics ? (b as MuConnectDiagnostics).lastConnectFailure : null) ??
          ConnectFailure(kind: 'network', error: err);
    }
    _startPolling();
    return err;
  }

  void _startPolling() {
    _pollTimer?.cancel();
    _pollTimer = _scheduler.periodic(_hidden ? hiddenPollInterval : pollInterval, () => unawaited(pump()));
  }

  /// With the app off screen once a second is enough for alerts, and saves battery with "Stay connected" on. The
  /// native queue keeps only the newest snapshot meanwhile.
  static const hiddenPollInterval = Duration(seconds: 1);
  bool _hidden = false;

  set hidden(bool v) {
    if (_hidden == v) return;
    _hidden = v;
    if (_pollTimer == null) return;
    _startPolling();
    if (!v) unawaited(pump());
  }

  /// One poll pass (called by the timer; public so tests can drive it deterministically).
  Future<void> pump() async {
    if (_ticking || _disposed) return;
    _ticking = true;
    final gen = _gen;
    try {
      for (var i = 0; i < maxEventsPerTick; i++) {
        if (gen != _gen) break;
        Object? decoded;
        final b = _binding;
        if (b is MuBytesBinding) {
          final bytes = (b as MuBytesBinding).pollBytes();
          if (bytes == null) break;
          try {
            decoded = bytes.length > isolateThreshold
                ? await _bigBytesDecoder(bytes)
                : jsonDecode(utf8.decode(bytes));
          } catch (_) {
            continue; // malformed frame
          }
        } else {
          final raw = b.pollRaw();
          if (raw == null) break;
          try {
            decoded = raw.length > isolateThreshold ? await _bigDecoder(raw) : jsonDecode(raw);
          } catch (_) {
            continue; // malformed frame
          }
        }
        if (gen != _gen) break; // disconnected/reconnected while decoding
        if (decoded is Map) _handle(asMap(decoded));
      }
    } finally {
      _ticking = false;
    }
  }

  void _handle(Map<String, dynamic> ev) {
    final c = ev['conn'];
    if (c is int && c != _binding.conn) return; // stale connection
    switch (asStr(ev['type'])) {
      case 'reply':
        final id = asStr(ev['id']);
        final comp = _pending.remove(id);
        if (comp != null && !comp.isCompleted) comp.complete(Reply.fromData(ev['data']));
      case 'status':
        final ev2 = StatusEvent(
          state: asStr(ev['state']),
          host: asStr(ev['host']),
          kind: asStr(ev['kind']),
          code: asStr(ev['code']),
          error: asStr(ev['error']),
          retryable: asBool(ev['retryable'], true),
          reason: asStr(ev['reason']),
        );
        if (ev2.isTerminal) _failPending('disconnected');
        _emit(ev2);
      case 'welcome':
        _emit(WelcomeEvent(host: asStr(ev['host']), caps: Caps.parse(ev)));
      case 'snapshot':
        final d = ev['data'];
        if (d is Map) _emit(SnapshotEvent(asMap(d)));
      case 'error':
        _emit(ErrorEvent(
          kind: asStr(ev['kind']),
          code: asStr(ev['code']),
          error: asStr(ev['error']),
          retryable: asBool(ev['retryable'], true),
        ));
      default:
        _emit(OtherEvent(ev));
    }
  }

  void _emit(TransportEvent e) {
    if (!_events.isClosed) _events.add(e);
  }

  @override
  Future<Reply> request(String action, Map<String, dynamic> params,
      {Duration timeout = const Duration(seconds: 20)}) async {
    final id = 't-${_seq++}';
    final comp = Completer<Reply>();
    _pending[id] = comp;
    final gen = _gen;
    final timer = _scheduler.timer(timeout, () {
      if (_pending.remove(id) != null && !comp.isCompleted) comp.complete(Reply.failure('timeout'));
    });
    String payload;
    try {
      final message = {'id': id, 'action': action, 'params': params};
      payload = _looksBig(params) ? await _encodeInIsolate(message) : jsonEncode(message);
    } catch (_) {
      _pending.remove(id);
      timer.cancel();
      return Reply.failure('invalid_json');
    }
    if (gen != _gen || _disposed) {
      // Disconnected while encoding: _failPending already completed it.
      if (_pending.remove(id) != null && !comp.isCompleted) comp.complete(Reply.failure('disconnected'));
    } else {
      final err = _binding.send(payload);
      if (err != null && _pending.remove(id) != null && !comp.isCompleted) {
        comp.complete(Reply.failure(err));
      }
    }
    try {
      return await comp.future;
    } finally {
      timer.cancel();
    }
  }

  /// Static on purpose: a closure inside [request] would also carry its completer and timer to the isolate,
  /// which Dart refuses to send.
  static Future<String> _encodeInIsolate(Map<String, dynamic> message) => Isolate.run(() => jsonEncode(message));

  static bool _looksBig(Map<String, dynamic> params) {
    final att = params['attachments'];
    if (att is List && att.isNotEmpty) return true;
    final b = params['base64_data'];
    return b is String && b.length > 32 * 1024;
  }

  void _failPending(String error) {
    if (_pending.isEmpty) return;
    final all = List<Completer<Reply>>.of(_pending.values);
    _pending.clear();
    for (final c in all) {
      if (!c.isCompleted) c.complete(Reply.failure(error));
    }
  }

  @override
  Future<void> disconnect() async {
    _gen++;
    _pollTimer?.cancel();
    _pollTimer = null;
    _binding.disconnect();
    _failPending('disconnected');
  }

  @override
  void dispose() {
    _disposed = true;
    _gen++;
    _pollTimer?.cancel();
    _pollTimer = null;
    _binding.disconnect();
    _failPending('disconnected');
    _events.close();
  }
}
