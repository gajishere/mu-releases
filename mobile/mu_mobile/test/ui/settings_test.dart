import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/state/notification_service.dart';
import 'package:mu_mobile/state/ticket_store.dart';
import 'package:mu_mobile/ui/material.dart';
import 'package:mu_mobile/ui/screens/settings_screen.dart';

import 'support/fake_backend.dart';
import 'support/harness.dart';

Future<void> openSettings(WidgetTester t) async {
  await t.tap(find.byIcon(Icons.settings_outlined).first);
  await settle(t);
}

Map<String, dynamic> withBypass(bool on) {
  final m = cloneMap(fixture('snapshot_running'));
  m['bypass'] = on;
  return m;
}

void main() {
  for (final scale in [1.0, 1.3]) {
    testWidgets('settings: renders at 360x740, text scale $scale', (t) async {
      final rig = Rig(backend: TestBackend());
      await pumpApp(t, rig, textScale: scale);
      await rig.connect(t, withBypass(true), open: false);
      await openSettings(t);
      expectNoException(t);
      expect(find.text('Stay connected in background'), findsOneWidget);
      await t.scrollUntilVisible(find.text('Forget this desktop'), 300, scrollable: find.byType(Scrollable).last);
      await t.scrollUntilVisible(find.textContaining('end-to-end encrypted over iroh'), 300, scrollable: find.byType(Scrollable).last);
      expectNoException(t);
      await t.tap(find.byIcon(Icons.arrow_back_rounded));
      await settle(t);
      await rig.shutdown(t);
    });
  }

  testWidgets('settings: stay connected asks permission through the service and starts it', (t) async {
    final backend = TestBackend();
    final rig = Rig(backend: backend);
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'), open: false);
    await openSettings(t);
    // Connecting never asks by itself.
    final before = backend.permissionRequests;
    expect(before, 0);
    await t.runAsync(() async {
      await t.tap(find.text('Stay connected in background'));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await settle(t);
    expect(backend.permissionRequests, before + 1); // the toggle asks exactly once
    expect(backend.serviceRunning, isTrue);
    expect(rig.core.notifications.stayConnected.value, isTrue);
    expect(find.textContaining('persistent notification'), findsOneWidget);
    await t.tap(find.byIcon(Icons.arrow_back_rounded));
    await settle(t);
    await rig.shutdown(t);
  });

  testWidgets('settings: denied permission keeps it off and explains', (t) async {
    final backend = TestBackend(permission: false);
    final rig = Rig(backend: backend);
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'), open: false);
    await openSettings(t);
    await t.runAsync(() async {
      await t.tap(find.text('Stay connected in background'));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await settle(t);
    expect(rig.core.notifications.stayConnected.value, isFalse);
    expect(find.textContaining('blocked'), findsWidgets);
    await t.tap(find.byIcon(Icons.arrow_back_rounded));
    await settle(t);
    await rig.shutdown(t);
  });

  testWidgets('settings: notification type toggles persist and gate notifications', (t) async {
    final tickets = MemoryTicketStore();
    final rig = Rig(backend: TestBackend(), tickets: tickets);
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'), open: false);
    await openSettings(t);
    await t.runAsync(() async {
      await t.tap(find.text('Approvals and questions'));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await settle(t);
    expect(rig.core.notifications.notifyApprovals.value, isFalse);
    expect(tickets.flags[NotificationService.prefNotifyApprovals], isFalse);
    expect(rig.core.notifications.notifyFinished.value, isTrue);
    await t.tap(find.byIcon(Icons.arrow_back_rounded));
    await settle(t);
    await rig.shutdown(t);
  });

  testWidgets('settings: send test notification shows one', (t) async {
    final backend = TestBackend();
    final rig = Rig(backend: backend);
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'), open: false);
    await openSettings(t);
    await t.scrollUntilVisible(find.text('Send test notification'), 200, scrollable: find.byType(Scrollable).last);
    await t.runAsync(() async {
      await t.tap(find.text('Send test notification'));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await settle(t);
    expect(backend.shown.single.kind, 'test');
    expect(find.text('Test notification sent.'), findsOneWidget);
    await t.tap(find.byIcon(Icons.arrow_back_rounded));
    await settle(t);
    await rig.shutdown(t);
  });

  testWidgets('settings: bypass on offers Turn approvals on, which sends set_bypass off after confirming', (t) async {
    final rig = Rig(backend: TestBackend());
    await pumpApp(t, rig);
    await rig.connect(t, withBypass(true), open: false);
    await openSettings(t);
    // (the shell strip behind this route says "Turn on")
    final off = find.descendant(of: find.byType(SettingsScreen), matching: find.text('Turn approvals on'));
    await t.scrollUntilVisible(off, 200, scrollable: find.byType(Scrollable).last);
    await t.ensureVisible(off);
    await settle(t);
    expect(find.text('Approvals are off'), findsOneWidget);
    expect(find.textContaining('only be switched off from an approval request'), findsOneWidget);
    await t.tap(off);
    await settle(t);
    expect(rig.fake.sentOf('set_bypass'), isEmpty);
    expect(find.text('Turn approvals back on?'), findsOneWidget);
    await t.tap(find.text('Turn on approvals'));
    await settle(t);
    expect(rig.fake.sentOf('set_bypass').single.params['on'], false);
    await t.tap(find.byIcon(Icons.arrow_back_rounded));
    await settle(t);
    await rig.shutdown(t);
  });

  testWidgets('settings: bypass off shows no Turn approvals on button', (t) async {
    final rig = Rig(backend: TestBackend());
    await pumpApp(t, rig);
    await rig.connect(t, withBypass(false), open: false);
    await openSettings(t);
    await t.scrollUntilVisible(find.text('Approvals are on'), 200, scrollable: find.byType(Scrollable).last);
    expect(find.text('Turn approvals on'), findsNothing);
    await t.tap(find.byIcon(Icons.arrow_back_rounded));
    await settle(t);
    await rig.shutdown(t);
  });

  testWidgets('settings: forget this desktop confirms, then disconnects', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'), open: false);
    await openSettings(t);
    await t.scrollUntilVisible(find.text('Forget this desktop'), 300, scrollable: find.byType(Scrollable).last);
    await t.tap(find.text('Forget this desktop'));
    await settle(t);
    expect(find.textContaining('Forget Studio PC?'), findsOneWidget);
    expect(rig.fake.disconnectCalls, 0);
    await t.runAsync(() async {
      await t.tap(find.text('Forget'));
      await Future<void>.delayed(const Duration(milliseconds: 30));
    });
    await settle(t);
    expect(rig.fake.disconnectCalls, greaterThan(0));
    await rig.shutdown(t);
  });

  testWidgets('settings: desktop without notification support says so', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'), open: false);
    await openSettings(t);
    expect(find.textContaining('available in the Android app'), findsOneWidget);
    expect(find.text('Approvals and questions'), findsNothing);
    await t.tap(find.byIcon(Icons.arrow_back_rounded));
    await settle(t);
    await rig.shutdown(t);
  });
}
