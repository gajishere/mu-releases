import 'dart:async';

import 'package:flutter/foundation.dart';

import '../protocol/protocol.dart';
import '../transport/scheduler.dart';
import 'connection_controller.dart';
import 'notification_backend.dart';
import 'notification_logic.dart';
import 'ticket_store.dart';

/// State of the "Stay connected in background" foreground service.
enum StayStatus {
  /// Not running (toggle off, or stopped because the link needs re-pairing / failed for good).
  off,

  /// Running: the process is kept alive.
  running,

  /// Android ended the service (foreground-service time budget). Resumes when the app is opened.
  pausedByAndroid,

  /// Stopped by Mu after being offline for [NotificationService.offlineGiveUp]. Resumes when connected.
  gaveUpOffline,
}

/// User-toggled "Stay connected in background" + attention notifications.
///
/// Everything degrades to a no-op where the platform has no support (tests, Windows preview).
/// The notification permission is requested by [setStayConnected], [sendTest], [ensurePermission]
/// and once, automatically, at the first successful connection (never at app start).
class NotificationService {
  NotificationService({
    required this.tickets,
    NotificationBackend? backend,
    NotificationPolicy? policy,
    MuScheduler scheduler = const SystemScheduler(),
    this.offlineGiveUp = const Duration(minutes: 30),
  })  : backend = backend ?? _defaultBackend(),
        _policy = policy ?? NotificationPolicy(),
        _scheduler = scheduler;

  static NotificationBackend _defaultBackend() {
    try {
      final b = PluginNotificationBackend();
      return b.supported ? b : const NoopNotificationBackend();
    } catch (_) {
      return const NoopNotificationBackend();
    }
  }

  final TicketStore tickets;
  final NotificationBackend backend;
  final NotificationPolicy _policy;
  final MuScheduler _scheduler;

  /// How long the service may keep "reconnecting" before Mu stops it (with a notification).
  final Duration offlineGiveUp;

  /// Whether the foreground service ("Stay connected in background") is running.
  final ValueNotifier<bool> stayConnected = ValueNotifier<bool>(false);

  /// Why the service is (not) running; the UI can show "Paused by Android".
  final ValueNotifier<StayStatus> stayStatus = ValueNotifier<StayStatus>(StayStatus.off);

  /// True after the user denied the notification permission (also when permanently).
  final ValueNotifier<bool> permissionDenied = ValueNotifier<bool>(false);

  /// Last known permission state (`unknown` until asked / checked).
  final ValueNotifier<NotifPermission> permissionState = ValueNotifier<NotifPermission>(NotifPermission.unknown);

  /// Whether this platform can show notifications / run the service at all (hide the toggle if not).
  bool get supported => backend.supported;

  static const String prefNotifyApprovals = 'mu_notify_approvals';
  static const String prefNotifyFinished = 'mu_notify_finished';
  static const String prefPermissionAsked = 'mu_notif_permission_asked';

  /// Which notification types are raised (both on by default; persisted).
  final ValueNotifier<bool> notifyApprovals = ValueNotifier<bool>(true);
  final ValueNotifier<bool> notifyFinished = ValueNotifier<bool>(true);

  bool _disposed = false;
  bool _want = false; // the persisted "stay connected" preference
  bool _asked = false; // the permission prompt was shown once already
  Timer? _giveUpTimer;

  Future<void> setNotifyApprovals(bool on) async {
    notifyApprovals.value = on;
    await tickets.saveFlag(prefNotifyApprovals, on);
  }

  Future<void> setNotifyFinished(bool on) async {
    notifyFinished.value = on;
    await tickets.saveFlag(prefNotifyFinished, on);
  }

  void _setPermission(NotifPermission p) {
    if (_disposed) return;
    permissionState.value = p;
    permissionDenied.value = p == NotifPermission.denied || p == NotifPermission.permanentlyDenied;
  }

  /// Checks (never prompts) and publishes the current permission, e.g. after the user came back
  /// from the system settings.
  Future<NotifPermission> refreshPermission() async {
    if (!supported) {
      _setPermission(NotifPermission.unsupported);
      return NotifPermission.unsupported;
    }
    final b = backend;
    final NotifPermission p = b is NotificationBackendExt
        ? await (b as NotificationBackendExt).permissionStatus()
        : (await backend.hasPermission() ? NotifPermission.granted : NotifPermission.unknown);
    final shown = p == NotifPermission.unknown && _asked ? NotifPermission.denied : p;
    _setPermission(shown);
    return shown;
  }

  /// Asks for the notification permission (a no-op prompt-wise when already granted) and returns
  /// the outcome. Call it from the UI when the user turns a notification type on. The system
  /// dialog is only shown while the app is visible; `permanentlyDenied` means only the system
  /// settings can still grant it.
  Future<NotifPermission> ensurePermission() async {
    if (!supported) {
      _setPermission(NotifPermission.unsupported);
      return NotifPermission.unsupported;
    }
    _markAsked();
    final b = backend;
    final NotifPermission p = b is NotificationBackendExt
        ? await (b as NotificationBackendExt).requestPermissionStatus()
        : (await backend.requestPermission() ? NotifPermission.granted : NotifPermission.denied);
    _setPermission(p);
    return p;
  }

  void _markAsked() {
    if (_asked) return;
    _asked = true;
    unawaited(tickets.saveFlag(prefPermissionAsked, true));
  }

  /// Raises a sample notification (asks for the permission first). False when it could not be shown.
  Future<bool> sendTest() async {
    if (!supported) return false;
    if (!await backend.hasPermission() && await ensurePermission() != NotifPermission.granted) {
      return false;
    }
    await backend.show(const NotifyEvent(
      channel: NotifyChannel.runFinished,
      kind: 'test',
      sessionId: '',
      title: 'Mu test notification',
      body: 'Notifications from your desktop will look like this.',
    ));
    return true;
  }

  String _host = '';
  bool _connected = false;
  void Function(String sessionId)? _onOpenSession;

  Future<void> init({void Function(String sessionId)? onOpenSession}) async {
    _onOpenSession = onOpenSession;
    await backend.init((sid) => _onOpenSession?.call(sid));
    final b = backend;
    if (b is NotificationBackendExt) (b as NotificationBackendExt).setServiceTimeoutHandler(_onServiceTimeout);
    notifyApprovals.value = await tickets.loadFlag(prefNotifyApprovals);
    notifyFinished.value = await tickets.loadFlag(prefNotifyFinished);
    _asked = await tickets.loadFlag(prefPermissionAsked, fallback: false);
    _want = await tickets.loadStayConnected();
    _policy.handled = await tickets.loadText(prefHandled);
    if (_disposed) return;
    await refreshPermission();
    if (_want && supported && await backend.hasPermission()) {
      if (await backend.startService(_text())) _setRunning();
    }
    final launch = await backend.launchSessionId();
    if (launch != null) _onOpenSession?.call(launch);
  }

  void _setRunning() {
    if (_disposed) return;
    stayConnected.value = true;
    stayStatus.value = StayStatus.running;
  }

  void _setStopped(StayStatus status) {
    if (_disposed) return;
    _giveUpTimer?.cancel();
    _giveUpTimer = null;
    stayConnected.value = false;
    stayStatus.value = status;
  }

  /// Turns the foreground service on/off. Turning it on asks for `POST_NOTIFICATIONS` first; the
  /// result is false (and the toggle stays off) when the user denies it or the service fails.
  Future<bool> setStayConnected(bool on) async {
    if (!on) {
      _want = false;
      await backend.stopService();
      await tickets.saveStayConnected(false);
      if (!_disposed) permissionDenied.value = false;
      _setStopped(StayStatus.off);
      return true;
    }
    if (!supported) return false;
    final granted = await ensurePermission() == NotifPermission.granted;
    if (!granted) return false;
    final started = await backend.startService(_text());
    if (!started) return false;
    _want = true;
    await tickets.saveStayConnected(true);
    _setRunning();
    _armGiveUpIfOffline();
    return true;
  }

  String _text() {
    final h = _host.isEmpty ? 'desktop' : _host;
    return _connected ? 'Mu connected to $h' : 'Mu reconnecting to $h';
  }

  /// Keeps the ongoing notification text in sync with the connection.
  void updateConnection({required bool connected, required String host}) {
    _connected = connected;
    _host = host;
    if (stayConnected.value) unawaited(backend.updateService(_text()));
  }

  /// Feed every connection state change (and pass whether the app is visible). Starts/stops the
  /// service accordingly: stopped on `needsRepair`/fatal `offline`/`unpaired`, given up after
  /// [offlineGiveUp] of reconnecting, restarted when connected again in the foreground. Never asks
  /// for the notification permission: the card on the session list and Settings do, when tapped.
  void onConnectionPhase(ConnState state, {bool foreground = true}) {
    if (_disposed) return;
    switch (state) {
      case ConnState.connected:
        _giveUpTimer?.cancel();
        _giveUpTimer = null;
        if (foreground) {
          if (_want && !stayConnected.value) unawaited(_restart());
        }
      case ConnState.connecting || ConnState.reconnecting:
        _armGiveUpIfOffline();
      case ConnState.needsRepair || ConnState.offline || ConnState.unpaired:
        _giveUpTimer?.cancel();
        _giveUpTimer = null;
        if (stayConnected.value) unawaited(_stopForLink());
    }
  }

  Future<void> _stopForLink() async {
    await backend.stopService();
    _setStopped(StayStatus.off);
  }

  Future<void> _restart() async {
    if (!supported || !await backend.hasPermission()) return;
    if (_disposed || stayConnected.value) return;
    if (await backend.startService(_text())) _setRunning();
  }

  void _armGiveUpIfOffline() {
    if (_disposed || !stayConnected.value || _giveUpTimer != null || _connected) return;
    _giveUpTimer = _scheduler.timer(offlineGiveUp, _giveUp);
  }

  Future<void> _giveUp() async {
    _giveUpTimer = null;
    if (_disposed || !stayConnected.value || _connected) return;
    await backend.stopService();
    _setStopped(StayStatus.gaveUpOffline);
    final h = _host.isEmpty ? 'your desktop' : _host;
    await backend.show(NotifyEvent(
      channel: NotifyChannel.runFinished,
      kind: 'service_gaveup',
      sessionId: '',
      title: 'Mu stopped reconnecting',
      body: 'Could not reach $h for ${offlineGiveUp.inMinutes} minutes. Open Mu to try again.',
    ));
  }

  /// Android ended the service (its time budget ran out). One notification, status flips.
  void _onServiceTimeout() {
    if (_disposed) return;
    unawaited(backend.stopService());
    _setStopped(StayStatus.pausedByAndroid);
    unawaited(backend.show(const NotifyEvent(
      channel: NotifyChannel.runFinished,
      kind: 'service_paused',
      sessionId: '',
      title: 'Mu paused in the background',
      body: 'Android limits how long Mu can stay connected. Open Mu to resume.',
    )));
  }

  /// The app came to the foreground: restart a service that Android paused or Mu gave up on
  /// (Android only allows starting it while the app is visible).
  Future<void> onForeground() async {
    if (_disposed || !_want || stayConnected.value) return;
    final s = stayStatus.value;
    if (s == StayStatus.pausedByAndroid || s == StayStatus.gaveUpOffline) await _restart();
  }

  /// Feed every applied snapshot; raises notifications while the app is not in the foreground.
  void onSnapshot(MuSnapshot s, {required bool foreground}) {
    if (_disposed) return;
    final before = _policy.handled;
    final events = _policy.evaluate(s, appInForeground: foreground);
    if (_policy.handled != before) unawaited(tickets.saveText(prefHandled, _policy.handled));
    for (final e in events) {
      final on = e.channel == NotifyChannel.approvals ? notifyApprovals.value : notifyFinished.value;
      if (!on) continue;
      unawaited(backend.show(e));
    }
  }

  static const prefHandled = 'mu_alerts_handled';

  void resetPolicy() {
    _policy.reset();
    unawaited(tickets.saveText(prefHandled, ''));
  }

  void dispose() {
    if (_disposed) return;
    _disposed = true;
    _giveUpTimer?.cancel();
    _giveUpTimer = null;
    final b = backend;
    if (b is NotificationBackendExt) (b as NotificationBackendExt).setServiceTimeoutHandler(null);
    stayConnected.dispose();
    stayStatus.dispose();
    permissionDenied.dispose();
    permissionState.dispose();
    notifyApprovals.dispose();
    notifyFinished.dispose();
  }
}
