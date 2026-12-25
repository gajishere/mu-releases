import 'dart:async';

import 'package:flutter/foundation.dart';

import '../protocol/protocol.dart';
import '../transport/scheduler.dart';
import '../transport/transport.dart';
import 'app_version.dart';
import 'ticket_store.dart';

enum ConnState {
  /// No ticket stored: show pairing.
  unpaired,

  /// First attempt in flight.
  connecting,
  connected,

  /// Link lost; a retry is scheduled or in flight (exponential backoff, max 60 s).
  reconnecting,

  /// The desktop refused the phone (`kind:"auth"`): retries are stopped, ask to re-pair.
  needsRepair,

  /// Not trying: retries are paused (app in background without the foreground service), or a
  /// non-retryable error stopped them. [ConnectionController.retryNow] / returning to the
  /// foreground resumes.
  offline,
}

/// Owns the connection lifecycle: ticket persistence, connect, backoff, auth stop, background pause.
class ConnectionController extends ChangeNotifier {
  ConnectionController({
    required MuTransport transport,
    required TicketStore tickets,
    required Future<String> Function() keyDir,
    MuScheduler scheduler = const SystemScheduler(),
    this.deviceName = 'Mu Mobile',
    this.appVersion = kAppVersion,
    this.caps = kClientCaps,
    Future<Reply> Function()? probe,
    this.probeAfter = const Duration(seconds: 30),
  })  : _transport = transport,
        _tickets = tickets,
        _keyDir = keyDir,
        _scheduler = scheduler,
        _probe = probe {
    _sub = _transport.events.listen(_onEvent);
  }

  final MuTransport _transport;
  final TicketStore _tickets;
  final Future<String> Function() _keyDir;
  final MuScheduler _scheduler;

  /// Liveness probe sent on resume (default: a `state` request with a 5 s timeout). `MuCore`
  /// passes one that also applies the returned snapshot.
  final Future<Reply> Function()? _probe;

  /// Backgrounded at least this long (without the foreground service) -> probe on resume.
  final Duration probeAfter;
  DateTime? _backgroundedAt;
  int _probeSeq = 0;
  final String deviceName, appVersion;
  final List<String> caps;
  late final StreamSubscription<TransportEvent> _sub;

  ConnState _state = ConnState.unpaired;
  String _host = '';
  String? _lastError;
  String _lastErrorKind = '';
  String _lastErrorCode = '';
  String? _ticket;
  int _attempt = 0;
  DateTime? _nextRetryAt;
  Timer? _retryTimer;
  bool _everConnected = false;
  bool _foreground = true;
  bool _keepAlive = false;
  bool _disposed = false;
  int _connectSeq = 0;
  int _failedSeq = -1;

  ConnState get state => _state;
  bool get isConnected => _state == ConnState.connected;

  /// Desktop host name (last known; persisted).
  String get host => _host;
  String? get lastError => _lastError;

  /// `auth|network|timeout|stale|protocol|internal` of the last failure ('' when none).
  String get lastErrorKind => _lastErrorKind;

  /// Machine code of the last failure (`bad_ticket`, `key_corrupt`, `abi_mismatch`, ...; '' if none).
  String get lastErrorCode => _lastErrorCode;
  bool get hasTicket => _ticket != null;

  /// The current code never led to a connection: a refusal is about the code, not about a removed pairing.
  bool get firstPairing => !_everConnected && !_ticketFromStore;

  /// Number of retries scheduled since the last successful connect.
  int get attempt => _attempt;
  DateTime? get nextRetryAt => _nextRetryAt;
  bool get foreground => _foreground;
  bool get keepAlive => _keepAlive;

  /// True when automatic retries must not run (backgrounded without the foreground service).
  bool get retriesPaused => !_foreground && !_keepAlive;

  /// 2, 4, 8, 16, 32, then 60 seconds.
  static Duration backoff(int attempt) {
    final secs = attempt >= 5 ? 60 : 2 << attempt;
    return Duration(seconds: secs > 60 ? 60 : secs);
  }

  Future<void> init() async {
    final t = await _tickets.loadTicket();
    final h = await _tickets.loadHost();
    if (_disposed) return;
    if (h != null) _host = h;
    if (t == null || t.isEmpty) {
      _setState(ConnState.unpaired);
      return;
    }
    _ticket = t;
    _ticketFromStore = true;
    await _connectNow();
  }

  bool _ticketFromStore = false;

  /// Stores [ticket] and connects to it.
  Future<void> pair(String ticket) async {
    final t = ticket.trim();
    if (t.isEmpty) return;
    _ticket = t;
    _ticketFromStore = false;
    _attempt = 0;
    _everConnected = false;
    _lastError = null;
    _lastErrorKind = '';
    _lastErrorCode = '';
    _ticketRejected = false;
    await _connectNow();
    // Persist only a ticket the native side did not reject (a malformed paste must not be
    // saved and retried forever). A successful connect already saved it with the host name.
    if (_ticket == t && _state != ConnState.needsRepair && !_ticketRejected) {
      await _tickets.save(t, host: _host.isEmpty ? null : _host);
    }
  }

  bool _ticketRejected = false;

  /// Disconnects and forgets the desktop (back to [ConnState.unpaired]).
  Future<void> forget() async {
    _ticket = null;
    _cancelRetry();
    _attempt = 0;
    _everConnected = false;
    _host = '';
    _lastError = null;
    _lastErrorKind = '';
    _lastErrorCode = '';
    _ticketRejected = false;
    _probeSeq++;
    await _transport.disconnect();
    await _tickets.clear();
    _setState(ConnState.unpaired);
  }

  /// Reconnects now (resets the backoff).
  Future<void> retryNow() async {
    if (_ticket == null) return;
    _attempt = 0;
    await _connectNow();
  }

  /// The app moved to/from the foreground (wire to `AppLifecycleState`).
  void setForeground(bool fg) {
    if (_foreground == fg) return;
    _foreground = fg;
    if (!fg) {
      _backgroundedAt = _scheduler.now();
    } else {
      final since = _backgroundedAt;
      _backgroundedAt = null;
      if (_state == ConnState.connected &&
          !_keepAlive &&
          since != null &&
          _scheduler.now().difference(since) >= probeAfter) {
        unawaited(_probeLiveness());
      }
    }
    _applyPauseState(resumed: fg);
  }

  /// After a long suspend the native stale timer (monotonic clock, frozen in doze) may not have
  /// fired: ask for the state with a short timeout and reconnect right away if nothing comes back.
  Future<void> _probeLiveness() async {
    final seq = _connectSeq;
    final pseq = ++_probeSeq;
    final Reply r;
    try {
      r = await (_probe?.call() ??
          _transport.request('state', const <String, dynamic>{}, timeout: const Duration(seconds: 5)));
    } catch (_) {
      if (!_disposed && pseq == _probeSeq && _state == ConnState.connected) unawaited(retryNow());
      return;
    }
    if (_disposed || pseq != _probeSeq || seq != _connectSeq || _state != ConnState.connected) return;
    if (!r.ok) unawaited(retryNow());
  }

  /// The "stay connected in background" foreground service is on/off.
  void setKeepAlive(bool on) {
    if (_keepAlive == on) return;
    _keepAlive = on;
    _applyPauseState(resumed: !retriesPaused);
  }

  void _applyPauseState({required bool resumed}) {
    if (_ticket == null) return;
    if (resumed) {
      final paused = _state == ConnState.offline && !_fatal;
      if (paused || _state == ConnState.reconnecting) {
        _attempt = 0;
        unawaited(_connectNow());
      }
    } else if (retriesPaused) {
      if (_state == ConnState.reconnecting) {
        _cancelRetry();
        _setState(ConnState.offline);
      }
    }
  }

  bool _fatal = false;

  Future<void> _connectNow() async {
    if (_ticket == null || _disposed) return;
    final ticket = _ticket!;
    _cancelRetry();
    _fatal = false;
    final seq = ++_connectSeq;
    _setState(_everConnected || _attempt > 0 ? ConnState.reconnecting : ConnState.connecting);
    String? err;
    ConnectFailure? failure;
    try {
      final dir = await _keyDir();
      if (_disposed || seq != _connectSeq || _ticket == null) return;
      final t = _transport;
      err = await t.connect(ConnectParams(
        ticket: ticket,
        deviceName: deviceName,
        keyDir: dir,
        appVersion: appVersion,
        caps: caps,
      ));
      if (err != null && t is ConnectDiagnostics) failure = (t as ConnectDiagnostics).lastConnectFailure;
    } catch (e) {
      err = '$e';
    }
    if (_disposed || seq != _connectSeq) return;
    if (err != null) {
      final f = failure ?? ConnectFailure(kind: 'network', error: err);
      _onFailure(kind: f.kind, retryable: !f.fatal, error: f.error.isEmpty ? err : f.error, code: f.code);
    }
  }

  void _onEvent(TransportEvent e) {
    if (_disposed || _ticket == null) return;
    switch (e) {
      case WelcomeEvent():
        _onConnected(e.host);
      case SnapshotEvent():
        if (_state == ConnState.connecting ||
            _state == ConnState.reconnecting ||
            _state == ConnState.offline) {
          _onConnected('');
        } else if (_lastErrorCode == 'snapshot_too_large') {
          // A snapshot fit again: the "too large" notice is over.
          _lastError = null;
          _lastErrorKind = '';
          _lastErrorCode = '';
          notifyListeners();
        }
      case StatusEvent():
        if (e.host.isNotEmpty && e.state == 'connecting') {
          _host = e.host;
          notifyListeners();
        }
        if (e.isTerminal) {
          _onFailure(kind: e.kind, retryable: e.retryable, error: e.error, code: e.code);
        }
      case ErrorEvent():
        if (e.isAuth) {
          _onFailure(kind: 'auth', retryable: false, error: e.error, code: e.code);
        } else if (e.error.isNotEmpty || e.code.isNotEmpty) {
          _lastError = e.error.isEmpty ? e.code : e.error;
          _lastErrorKind = e.kind;
          _lastErrorCode = e.code;
          notifyListeners();
        }
      case OtherEvent():
        break;
    }
  }

  void _onConnected(String host) {
    _cancelRetry();
    _attempt = 0;
    _everConnected = true;
    _fatal = false;
    _lastError = null;
    _lastErrorKind = '';
    _lastErrorCode = '';
    if (host.isNotEmpty) _host = host;
    if (_ticket != null) unawaited(_tickets.save(_ticket!, host: _host.isEmpty ? null : _host));
    _setState(ConnState.connected);
  }

  void _onFailure({
    required String kind,
    required bool retryable,
    required String error,
    String code = '',
  }) {
    if (_ticket == null) return;
    // A malformed ticket / identity-key problem never gets better by retrying.
    final rejected = kind == 'auth' || code == 'bad_ticket';
    final fatal = !retryable || rejected || code.startsWith('key_') || code == 'abi_mismatch';
    if (_state == ConnState.needsRepair) return;
    // One failure per attempt: connect() returning an error AND the queued status event. The
    // second report is dropped only when it adds nothing (a retryable one); a stronger
    // classification (auth / non-retryable) always wins, so the queued event can still upgrade it.
    if (_failedSeq == _connectSeq && (_retryTimer != null || _fatal) && !fatal) return;
    _lastError = error.isEmpty ? (kind.isEmpty ? 'Connection lost' : kind) : error;
    _lastErrorKind = kind;
    _lastErrorCode = code;
    if (rejected) {
      _cancelRetry();
      if (code == 'bad_ticket') {
        _ticketRejected = true;
        // A stored ticket that is malformed can never work: drop it. A freshly pasted one was
        // never saved, and the previously stored (valid) ticket must survive.
        if (_ticketFromStore) unawaited(_tickets.clear());
      }
      _setState(ConnState.needsRepair);
      return;
    }
    _failedSeq = _connectSeq;
    if (!retryable || fatal) {
      _cancelRetry();
      _fatal = true;
      _setState(ConnState.offline);
      return;
    }
    if (retriesPaused) {
      _cancelRetry();
      _setState(ConnState.offline);
      return;
    }
    _scheduleRetry();
  }

  void _scheduleRetry() {
    _cancelRetry();
    final delay = backoff(_attempt);
    _attempt++;
    _nextRetryAt = _scheduler.now().add(delay);
    _retryTimer = _scheduler.timer(delay, () {
      _retryTimer = null;
      if (_disposed || _ticket == null) return;
      if (retriesPaused) {
        _setState(ConnState.offline);
        return;
      }
      unawaited(_connectNow());
    });
    _setState(ConnState.reconnecting);
  }

  void _cancelRetry() {
    _retryTimer?.cancel();
    _retryTimer = null;
    _nextRetryAt = null;
  }

  void _setState(ConnState s) {
    _state = s;
    if (!_disposed) notifyListeners();
  }

  @override
  void dispose() {
    _disposed = true;
    _retryTimer?.cancel();
    unawaited(_sub.cancel());
    super.dispose();
  }
}
