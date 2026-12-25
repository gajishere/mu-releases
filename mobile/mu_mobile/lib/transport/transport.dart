import 'dart:async';

import '../protocol/protocol.dart';
import '../state/app_version.dart';

/// Parameters of one connection attempt.
class ConnectParams {
  const ConnectParams({
    required this.ticket,
    required this.deviceName,
    required this.keyDir,
    this.appVersion = kAppVersion,
    this.caps = const <String>[],
  });
  final String ticket, deviceName, keyDir, appVersion;
  final List<String> caps;
}

/// Why a connect attempt failed synchronously (before any status event).
class ConnectFailure {
  const ConnectFailure({this.kind = 'network', this.code = '', this.error = '', this.retryable = true});

  /// `auth|network|timeout|stale|protocol|internal`
  final String kind, code, error;
  final bool retryable;

  /// The ticket itself is unusable (malformed) or the desktop refused it: re-pair, never retry.
  bool get needsRepair => kind == 'auth' || code == 'bad_ticket';

  /// Retrying cannot help (bad ticket, identity key problems, native ABI mismatch...).
  bool get fatal => !retryable || needsRepair || code.startsWith('key_') || code == 'abi_mismatch';

  /// A ticket that was refused this way must not be stored.
  bool get ticketRejected => needsRepair;

  /// Classifies a native connect result (`kind`/`code`/`error`/`retryable` keys optional).
  factory ConnectFailure.fromJson(Map<String, dynamic> m, {String fallbackError = 'Connection failed'}) {
    final kind = m['kind'] is String && (m['kind'] as String).isNotEmpty ? m['kind'] as String : 'network';
    final code = m['code'] is String ? m['code'] as String : '';
    final err = m['error'] is String && (m['error'] as String).isNotEmpty ? m['error'] as String : fallbackError;
    final f = ConnectFailure(kind: kind, code: code, error: err, retryable: m['retryable'] is bool ? m['retryable'] as bool : true);
    // bad_ticket / key_* are never worth retrying even if the native layer did not say so.
    return f.fatal && f.retryable
        ? ConnectFailure(kind: kind, code: code, error: err, retryable: false)
        : f;
  }
}

/// Optional capability of a [MuTransport]: details of the last synchronous connect failure.
/// (Separate interface so existing `implements MuTransport` classes keep compiling.)
abstract interface class ConnectDiagnostics {
  /// Set when the latest `connect()` returned an error, null after a successful start.
  ConnectFailure? get lastConnectFailure;
}

/// What the phone advertises in its hello (`client.caps`).
const List<String> kClientCaps = [
  'ctx',
  'lead',
  'activity',
  'delegated',
  'git',
  'queue',
  'sessions_meta',
  'models',
  'reply_errors',
  'bypass',
  'attention',
];

sealed class TransportEvent {
  const TransportEvent();
}

/// `{"type":"welcome","host","peer_id", proto?, caps?}`
class WelcomeEvent extends TransportEvent {
  const WelcomeEvent({this.host = '', this.caps = Caps.legacy});
  final String host;
  final Caps caps;
}

/// `{"type":"snapshot","data":{..}}` (already JSON-decoded, off the UI isolate when large).
class SnapshotEvent extends TransportEvent {
  const SnapshotEvent(this.data);
  final Map<String, dynamic> data;
}

/// `{"type":"status", state: connecting|error|disconnected, ...}`.
/// `error` = never got welcome; `disconnected` = was connected. Both are terminal.
class StatusEvent extends TransportEvent {
  const StatusEvent({
    required this.state,
    this.host = '',
    this.kind = '',
    this.code = '',
    this.error = '',
    this.retryable = true,
    this.reason = '',
  });
  final String state, host, kind, code, error, reason;
  final bool retryable;

  bool get isTerminal => state == 'error' || state == 'disconnected';
  bool get isAuth => kind == 'auth';
}

/// A desktop `{"type":"error"}` line (plus kind/code/retryable added by the native layer).
class ErrorEvent extends TransportEvent {
  const ErrorEvent({this.kind = '', this.code = '', this.error = '', this.retryable = true});
  final String kind, code, error;
  final bool retryable;
  bool get isAuth => kind == 'auth';
}

/// Any other desktop line, passed through.
class OtherEvent extends TransportEvent {
  const OtherEvent(this.raw);
  final Map<String, dynamic> raw;
}

abstract class MuTransport {
  /// Broadcast stream of events of the CURRENT connection only.
  Stream<TransportEvent> get events;

  /// Starts a connection attempt. Returns null when started, else an error message (the same
  /// failure is also delivered as a terminal [StatusEvent], so listeners must be idempotent).
  Future<String?> connect(ConnectParams params);

  /// Sends a command and resolves with its reply. Never throws.
  Future<Reply> request(String action, Map<String, dynamic> params,
      {Duration timeout = const Duration(seconds: 20)});

  /// Closes the connection. No events follow; pending requests fail with `disconnected`.
  Future<void> disconnect();

  void dispose();
}
