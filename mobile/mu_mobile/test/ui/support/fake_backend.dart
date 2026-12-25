import 'package:mu_mobile/state/notification_backend.dart';
import 'package:mu_mobile/state/notification_logic.dart';

/// A notification backend that pretends to be Android: records what it was asked to show.
class TestBackend implements NotificationBackend {
  TestBackend({this.permission = true});
  bool permission;
  final shown = <NotifyEvent>[];
  int permissionRequests = 0;
  bool serviceRunning = false;

  @override
  bool get supported => true;
  @override
  Future<void> init(void Function(String sessionId) onTap) async {}
  @override
  Future<bool> requestPermission() async {
    permissionRequests++;
    return permission;
  }

  @override
  Future<bool> hasPermission() async => permission;
  @override
  Future<void> show(NotifyEvent e) async => shown.add(e);
  @override
  Future<String?> launchSessionId() async => null;
  @override
  Future<bool> startService(String text) async => serviceRunning = true;
  @override
  Future<void> updateService(String text) async {}
  @override
  Future<void> stopService() async => serviceRunning = false;
}
