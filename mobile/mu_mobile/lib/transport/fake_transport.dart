import 'dart:async';

import '../protocol/protocol.dart';
import 'transport.dart';

/// One command seen by [FakeTransport].
class SentCommand {
  SentCommand(this.action, this.params);
  final String action;
  final Map<String, dynamic> params;
  @override
  String toString() => 'SentCommand($action, $params)';
}

typedef FakeResponder = Reply? Function(String action, Map<String, dynamic> params);

/// Replays fixture snapshots/replies and records the commands it receives. Used by tests and by a
/// desktop preview (no native library needed).
class FakeTransport implements MuTransport, ConnectDiagnostics {
  FakeTransport({this.host = 'Fake Desktop', this.responder});

  final String host;

  /// Return a [Reply] to answer a command, or null to fall back to `{ok:true}`.
  FakeResponder? responder;

  final StreamController<TransportEvent> _events = StreamController<TransportEvent>.broadcast();
  final List<SentCommand> sent = [];
  final List<ConnectParams> connectCalls = [];
  int disconnectCalls = 0;

  /// If set, [connect] returns this error instead of starting (and emits a terminal status).
  String? connectError;

  /// If set, [connect] fails synchronously with this classification (like `bad_ticket` natively)
  /// and emits the matching terminal status, like the real transport.
  ConnectFailure? connectFailure;

  @override
  ConnectFailure? lastConnectFailure;

  /// Completers of requests that are held until [releaseHeld] (for in-flight tests).
  bool holdReplies = false;
  final List<(Completer<Reply>, Reply)> _held = [];

  @override
  Stream<TransportEvent> get events => _events.stream;

  List<SentCommand> sentOf(String action) => [for (final s in sent) if (s.action == action) s];

  @override
  Future<String?> connect(ConnectParams params) async {
    connectCalls.add(params);
    lastConnectFailure = null;
    final f = connectFailure;
    if (f != null) {
      lastConnectFailure = f;
      emit(StatusEvent(state: 'error', kind: f.kind, code: f.code, error: f.error, retryable: f.retryable));
      return f.error;
    }
    if (connectError != null) {
      lastConnectFailure = ConnectFailure(kind: 'network', error: connectError!);
      emit(StatusEvent(state: 'error', kind: 'network', error: connectError!));
      return connectError;
    }
    return null;
  }

  /// Emits `status connecting` + `welcome` (+ optional first snapshot), like a real handshake.
  void handshake({Map<String, dynamic>? snapshot, Caps caps = Caps.legacy}) {
    emit(StatusEvent(state: 'connecting', host: host));
    emit(WelcomeEvent(host: host, caps: caps));
    if (snapshot != null) emitSnapshot(snapshot);
  }

  void emit(TransportEvent e) {
    if (!_events.isClosed) _events.add(e);
  }

  void emitSnapshot(Map<String, dynamic> data) => emit(SnapshotEvent(data));

  void emitStatus(String state, {String kind = '', bool retryable = true, String error = ''}) =>
      emit(StatusEvent(state: state, kind: kind, retryable: retryable, error: error, host: host));

  /// Replays [snapshots] one every [interval] (a desktop preview loop). Returns when done.
  Future<void> play(List<Map<String, dynamic>> snapshots,
      {Duration interval = const Duration(milliseconds: 350)}) async {
    for (final s in snapshots) {
      emitSnapshot(s);
      await Future<void>.delayed(interval);
    }
  }

  @override
  Future<Reply> request(String action, Map<String, dynamic> params,
      {Duration timeout = const Duration(seconds: 20)}) async {
    sent.add(SentCommand(action, params));
    final reply = responder?.call(action, params) ?? const Reply(ok: true, data: {'ok': true});
    if (holdReplies) {
      final c = Completer<Reply>();
      _held.add((c, reply));
      return c.future;
    }
    return reply;
  }

  /// Completes the requests held while [holdReplies] was set.
  void releaseHeld() {
    for (final (c, r) in _held) {
      if (!c.isCompleted) c.complete(r);
    }
    _held.clear();
  }

  @override
  Future<void> disconnect() async {
    disconnectCalls++;
    for (final (c, _) in _held) {
      if (!c.isCompleted) c.complete(Reply.failure('disconnected'));
    }
    _held.clear();
  }

  @override
  void dispose() {
    _events.close();
  }
}
