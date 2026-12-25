import 'package:mu_mobile/state/notification_backend.dart';
import 'package:mu_mobile/state/notification_logic.dart';

/// Fake Android backend with the optional [NotificationBackendExt] surface.
class ExtBackend implements NotificationBackend, NotificationBackendExt {
  NotifPermission result = NotifPermission.granted;
  NotifPermission current = NotifPermission.unknown;
  int requests = 0;
  bool serviceRunning = false;
  int starts = 0, stops = 0;
  String? launch;
  final shown = <NotifyEvent>[];
  void Function()? timeoutHandler;

  @override
  bool get supported => true;
  @override
  Future<void> init(void Function(String sessionId) onTap) async {}
  @override
  Future<bool> hasPermission() async => current == NotifPermission.granted;
  @override
  Future<bool> requestPermission() async => (await requestPermissionStatus()) == NotifPermission.granted;
  @override
  Future<NotifPermission> permissionStatus() async => current;
  @override
  Future<NotifPermission> requestPermissionStatus() async {
    requests++;
    if (current != NotifPermission.granted) current = result;
    return current;
  }

  @override
  void setServiceTimeoutHandler(void Function()? onTimeout) => timeoutHandler = onTimeout;
  @override
  Future<void> show(NotifyEvent e) async => shown.add(e);
  @override
  Future<String?> launchSessionId() async => launch;
  @override
  Future<bool> startService(String text) async {
    starts++;
    return serviceRunning = true;
  }

  @override
  Future<void> updateService(String text) async {}
  @override
  Future<void> stopService() async {
    stops++;
    serviceRunning = false;
  }
}
