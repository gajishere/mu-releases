import '../state/connection_controller.dart';
import '../state/session_store.dart';
import 'core_scope.dart';
import 'material.dart';

/// The desktop clock the live timers (Workers, Activity) read. It freezes while the phone is not connected
/// (the desktop is not telling us anything new), so elapsed times do not keep counting for a run we cannot see.
class UiClock extends ChangeNotifier {
  UiClock(this._store, [this._conn]) {
    _conn?.addListener(_sync);
    _sync();
  }

  final SessionStore _store;
  final ConnectionController? _conn;
  int? _frozenAt;

  /// True while the clock is frozen ("paused · offline").
  bool get paused => _frozenAt != null;

  /// Desktop "now" in epoch ms (frozen at the last value while offline).
  int now() => _frozenAt ?? _store.serverNowMs();

  void _sync() {
    final c = _conn;
    if (c == null) return;
    if (!c.isConnected && _frozenAt == null) {
      _frozenAt = _store.serverNowMs();
      notifyListeners();
    } else if (c.isConnected && _frozenAt != null) {
      _frozenAt = null;
      notifyListeners();
    }
  }

  @override
  void dispose() {
    _conn?.removeListener(_sync);
    super.dispose();
  }

  /// The shell's clock, or a plain (never frozen) one outside the shell.
  static UiClock of(BuildContext context) {
    final s = ShellScope.maybeOf(context);
    return s?.clock ?? _plain(CoreScope.of(context).store);
  }

  static final Expando<UiClock> _plains = Expando<UiClock>();
  static UiClock _plain(SessionStore s) => _plains[s] ??= UiClock(s);
}
