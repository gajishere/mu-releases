import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';
import 'package:mu_mobile/ui/material.dart';
import 'package:mu_mobile/ui/screens/session_screen.dart';
import 'package:mu_mobile/ui/screens/squad_screen.dart';
import 'package:mu_mobile/ui/widgets/composer.dart';

import 'support/harness.dart';

Map<String, dynamic> withBypass(bool on) => cloneMap(fixture('snapshot_running'))..['bypass'] = on;

Future<void> tapTab(WidgetTester t, String label) async {
  await t.tap(find.descendant(of: find.byType(TabBar), matching: find.byTooltip(label)));
  await t.pump();
}

void main() {
  testWidgets('system Back from another tab returns to Chat first, then to the sessions', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await tapTab(t, 'Workers');
    expect(find.byType(Composer).hitTestable(), findsNothing); // chat is hidden
    await t.binding.handlePopRoute();
    await t.pump();
    expect(find.byType(Composer).hitTestable(), findsOneWidget); // back on Chat
    await t.binding.handlePopRoute();
    await settle(t);
    expect(find.byType(SessionScreen), findsNothing);
    expect(find.text('Sessions'), findsOneWidget);
    await rig.shutdown(t);
  });

  testWidgets('Back with the session menu open closes the menu first', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await tapTab(t, 'Workers');
    await t.tap(find.byIcon(Icons.more_vert_rounded));
    await settle(t);
    expect(find.text('Models'), findsOneWidget);
    await t.binding.handlePopRoute();
    await settle(t);
    expect(find.text('Models'), findsNothing);
    expect(find.byType(Composer).hitTestable(), findsNothing); // the Workers tab is still the current one
    await rig.shutdown(t);
  });

  testWidgets('bypass on: a persistent strip shows on every tab and turns approvals back on', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, withBypass(true));
    expect(find.text('Approvals are off on the desktop'), findsOneWidget);
    for (final tab in ['Workers', 'Changes', 'Chat']) {
      await tapTab(t, tab);
      expect(find.text('Approvals are off on the desktop'), findsOneWidget, reason: 'strip on $tab');
    }
    await t.runAsync(() async {
      await t.tap(find.text('Turn on'));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await t.pump();
    final sent = rig.fake.sentOf('set_bypass').single.params;
    expect(sent['on'], false);
    await rig.shutdown(t);
  });

  testWidgets('bypass off: no strip; a failing turn-off shows its error', (t) async {
    final rig = Rig();
    rig.fake.responder = (a, p) => a == 'set_bypass' ? Reply.failure('timeout') : null;
    await pumpApp(t, rig);
    await rig.connect(t, withBypass(false));
    expect(find.text('Approvals are off on the desktop'), findsNothing);
    await rig.emit(t, withBypass(true));
    expect(find.text('Approvals are off on the desktop'), findsOneWidget);
    await t.runAsync(() async {
      await t.tap(find.text('Turn on'));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await t.pump();
    expect(find.textContaining('did not answer in time'), findsWidgets);
    expect(find.text('Approvals are off on the desktop'), findsOneWidget); // still on: the desktop said no
    await t.pump(const Duration(seconds: 6));
    await rig.shutdown(t);
  });

  testWidgets('another session that needs you badges the back arrow; the open one never counts itself', (t) async {
    final rig = Rig();
    final sem = t.ensureSemantics();
    await pumpApp(t, rig);
    // snapshot_running: open = "Refactor settings page", "Release checklist" waits for approval.
    await rig.connect(t, fixture('snapshot_running'));
    expect(find.bySemanticsLabel(RegExp('Back to sessions, 1 waiting for you')), findsOneWidget);
    await rig.shutdown(t);

    final other = Rig();
    await pumpApp(t, other);
    await other.connect(t, fixture('snapshot_approval')); // itself "needs_approval" in the list
    expect(find.bySemanticsLabel('Back to sessions'), findsOneWidget);
    sem.dispose();
    await other.shutdown(t);
  });

  testWidgets('shell survives text scale 2.0 (tabs, header, composer) without overflow', (t) async {
    final rig = Rig();
    await pumpApp(t, rig, textScale: 2.0);
    await rig.connect(t, fixture('snapshot_running'));
    for (final tab in ['Workers', 'Changes', 'Chat']) {
      await tapTab(t, tab);
      expectNoException(t);
    }
    await rig.shutdown(t);
  });

  testWidgets('text scale 2.0 with a pending approval does not overflow', (t) async {
    final rig = Rig();
    await pumpApp(t, rig, textScale: 2.0);
    await rig.connect(t, fixture('snapshot_approval'));
    await t.pump(const Duration(seconds: 1));
    expectNoException(t);
    expect(find.text('Deny'), findsOneWidget);
    await rig.shutdown(t);
  });

  testWidgets('text scale 1.5 with an approval and the offline banner does not overflow', (t) async {
    final rig = Rig();
    await pumpApp(t, rig, textScale: 1.5);
    await rig.connect(t, fixture('snapshot_question'));
    await rig.status(t, 'disconnected', kind: 'network', error: 'gone');
    await t.pump(const Duration(seconds: 1));
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('hidden tabs are not built until first visited', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    expect(find.byType(SquadScreen, skipOffstage: false), findsNothing);
    await tapTab(t, 'Workers');
    await tapTab(t, 'Chat');
    expect(find.byType(SquadScreen, skipOffstage: false), findsOneWidget);
    expectNoException(t);
    await rig.shutdown(t);
  });
}
