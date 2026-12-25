import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/state/connection_controller.dart';
import 'package:mu_mobile/state/notification_backend.dart';
import 'package:mu_mobile/state/notification_logic.dart';
import 'package:mu_mobile/state/notification_service.dart';
import 'package:mu_mobile/state/ticket_store.dart';
import 'package:mu_mobile/transport/scheduler.dart';

import 'support/ext_backend.dart';

void main() {
  late ExtBackend be;
  late MemoryTicketStore store;
  late FakeScheduler sched;
  late NotificationService svc;

  Future<void> settle() => Future<void>.delayed(Duration.zero);

  setUp(() async {
    be = ExtBackend();
    store = MemoryTicketStore();
    sched = FakeScheduler();
    svc = NotificationService(tickets: store, backend: be, scheduler: sched);
    await svc.init();
  });

  tearDown(() => svc.dispose());

  group('permission', () {
    test('not requested at startup', () {
      expect(be.requests, 0);
      expect(svc.permissionState.value, NotifPermission.unknown);
    });

    test('not requested by connecting; asking is remembered', () async {
      svc.onConnectionPhase(ConnState.connecting);
      expect(be.requests, 0);
      svc.onConnectionPhase(ConnState.connected);
      await settle();
      expect(be.requests, 0);
      await svc.ensurePermission();
      expect(be.requests, 1);
      expect(svc.permissionState.value, NotifPermission.granted);
      expect(store.flags[NotificationService.prefPermissionAsked], isTrue);
      svc.onConnectionPhase(ConnState.reconnecting);
      svc.onConnectionPhase(ConnState.connected);
      await settle();
      expect(be.requests, 1);
    });

    test('a later session does not ask again once the flag is stored', () async {
      store.flags[NotificationService.prefPermissionAsked] = true;
      final svc2 = NotificationService(tickets: store, backend: be, scheduler: sched);
      await svc2.init();
      svc2.onConnectionPhase(ConnState.connected);
      await settle();
      expect(be.requests, 0);
      expect(svc2.permissionState.value, NotifPermission.denied); // asked before, not granted
      svc2.dispose();
    });

    test('not asked while the app is in the background', () async {
      svc.onConnectionPhase(ConnState.connected, foreground: false);
      await settle();
      expect(be.requests, 0);
    });

    test('ensurePermission reports denied and permanentlyDenied', () async {
      be.result = NotifPermission.denied;
      expect(await svc.ensurePermission(), NotifPermission.denied);
      expect(svc.permissionDenied.value, isTrue);
      be.result = NotifPermission.permanentlyDenied;
      expect(await svc.ensurePermission(), NotifPermission.permanentlyDenied);
      expect(svc.permissionState.value, NotifPermission.permanentlyDenied);
      be.current = NotifPermission.granted; // user fixed it in system settings
      expect(await svc.refreshPermission(), NotifPermission.granted);
      expect(svc.permissionDenied.value, isFalse);
    });

    test('unsupported backend', () async {
      final s = NotificationService(tickets: MemoryTicketStore(), backend: const NoopNotificationBackend());
      await s.init();
      expect(await s.ensurePermission(), NotifPermission.unsupported);
      s.onConnectionPhase(ConnState.connected);
      s.dispose();
    });
  });

  group('foreground service lifecycle', () {
    Future<void> enable() async {
      be.current = NotifPermission.granted;
      svc.updateConnection(connected: true, host: 'Desk');
      expect(await svc.setStayConnected(true), isTrue);
      expect(svc.stayStatus.value, StayStatus.running);
    }

    test('Android timeout: stops cleanly, flips status, posts one notification', () async {
      await enable();
      be.timeoutHandler!();
      await settle();
      expect(svc.stayConnected.value, isFalse);
      expect(svc.stayStatus.value, StayStatus.pausedByAndroid);
      expect(be.serviceRunning, isFalse);
      expect(be.shown.where((e) => e.kind == 'service_paused').length, 1);
      // opening the app restarts it
      await svc.onForeground();
      expect(svc.stayStatus.value, StayStatus.running);
      expect(be.serviceRunning, isTrue);
    });

    test('needsRepair / fatal / unpaired stop the service; connected restarts it', () async {
      await enable();
      svc.onConnectionPhase(ConnState.needsRepair);
      await settle();
      expect(be.serviceRunning, isFalse);
      expect(svc.stayStatus.value, StayStatus.off);
      expect(store.stayConnected, isTrue); // the user's preference stays
      svc.onConnectionPhase(ConnState.connected);
      await settle();
      expect(be.serviceRunning, isTrue);
      expect(svc.stayConnected.value, isTrue);
      svc.onConnectionPhase(ConnState.offline);
      await settle();
      expect(be.serviceRunning, isFalse);
    });

    test('reconnecting forever is given up after 30 min with a notification', () async {
      await enable();
      svc.updateConnection(connected: false, host: 'Desk');
      svc.onConnectionPhase(ConnState.reconnecting);
      sched.advance(const Duration(minutes: 29));
      expect(svc.stayConnected.value, isTrue);
      sched.advance(const Duration(minutes: 2));
      await settle();
      expect(svc.stayConnected.value, isFalse);
      expect(svc.stayStatus.value, StayStatus.gaveUpOffline);
      expect(be.serviceRunning, isFalse);
      expect(be.shown.where((e) => e.kind == 'service_gaveup').length, 1);
    });

    test('a reconnect inside the window cancels the give-up timer', () async {
      await enable();
      svc.updateConnection(connected: false, host: 'Desk');
      svc.onConnectionPhase(ConnState.reconnecting);
      svc.updateConnection(connected: true, host: 'Desk');
      svc.onConnectionPhase(ConnState.connected);
      sched.advance(const Duration(hours: 2));
      expect(svc.stayConnected.value, isTrue);
      expect(be.shown.where((e) => e.kind == 'service_gaveup'), isEmpty);
    });

    test('toggling off stops the service and forgets the preference', () async {
      await enable();
      expect(await svc.setStayConnected(false), isTrue);
      expect(be.serviceRunning, isFalse);
      expect(svc.stayStatus.value, StayStatus.off);
      expect(store.stayConnected, isFalse);
      svc.onConnectionPhase(ConnState.connected);
      await settle();
      expect(be.serviceRunning, isFalse);
    });

    test('dispose cancels the timer and unregisters the timeout handler', () async {
      await enable();
      svc.updateConnection(connected: false, host: 'Desk');
      svc.onConnectionPhase(ConnState.reconnecting);
      expect(sched.pending, 1);
      svc.dispose();
      expect(sched.pending, 0);
      expect(be.timeoutHandler, isNull);
    });
  });

  group('notification content', () {
    test('public text never contains the command', () {
      const e = NotifyEvent(
          channel: NotifyChannel.approvals, kind: 'approval', sessionId: 's', title: 't', body: 'rm -rf /');
      expect(e.publicText, 'Mu needs your approval');
      expect(
          const NotifyEvent(channel: NotifyChannel.approvals, kind: 'question', sessionId: 's', title: '', body: 'q')
              .publicText,
          'Mu has a question');
      expect(
          const NotifyEvent(channel: NotifyChannel.runFinished, kind: 'done', sessionId: 's', title: '', body: 'b')
              .publicText,
          'Run finished');
    });

    test('private body is clipped to 160 chars', () {
      final long = 'x' * 500;
      expect(PluginNotificationBackend.clipBody(long).length, 160);
      expect(PluginNotificationBackend.clipBody('short'), 'short');
    });
  });
}
