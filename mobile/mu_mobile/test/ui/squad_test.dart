import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';
import 'package:mu_mobile/ui/material.dart';
import 'package:mu_mobile/ui/screens/squad_screen.dart';
import 'package:mu_mobile/ui/widgets/worker_card.dart';

import '../support/samples.dart' as samples;
import 'support/harness.dart';

Future<void> openTab(WidgetTester t, String label) async {
  final tab = find.descendant(of: find.byType(TabBar), matching: find.byTooltip(label));
  await t.tap(tab.evaluate().isEmpty ? find.text(label) : tab);
  await settle(t);
}

void main() {
  for (final scale in [1.0, 1.3]) {
    testWidgets('squad: running snapshot renders at 360x740, text scale $scale', (t) async {
      final rig = Rig();
      await pumpApp(t, rig, textScale: scale);
      await rig.connect(t, fixture('snapshot_running'));
      await openTab(t, 'Workers');
      expectNoException(t);
      expect(find.text('Coder #1'), findsOneWidget);
      // the live line from `activity`; counters and "What it's saying" only after expanding
      expect(find.textContaining('Editing', findRichText: true), findsWidgets);
      expect(find.textContaining('7 steps', findRichText: true), findsNothing);
      expect(find.text("What it's saying"), findsNothing);
      await t.tap(find.text('Coder #1'));
      await settle(t);
      expect(find.textContaining('7 steps', findRichText: true), findsWidgets);
      // the failed worker shows its error right under its header, without scrolling
      expect(find.text('cargo test exited with code 101'), findsOneWidget);
      expect(find.text('Tester #2'), findsOneWidget);
      expect(find.text('Failed'), findsOneWidget);
      expectNoException(t);
      await rig.shutdown(t);
    });
  }

  testWidgets('squad: failed first, subtitle counts, collapsed cards are short, expand state survives a tab switch', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await openTab(t, 'Workers');
    expect(find.text('2 workers  ·  1 failed  ·  1 running'), findsOneWidget);
    // Tester #2 (failed) sorts above Coder #1 (running)
    expect(t.getTopLeft(find.text('Tester #2')).dy, lessThan(t.getTopLeft(find.text('Coder #1')).dy));
    final card = find.ancestor(of: find.text('Coder #1'), matching: find.byType(WorkerCard)).first;
    expect(t.getSize(card).height, lessThan(200));
    await t.tap(find.text('Coder #1'));
    await settle(t);
    expect(t.getSize(card).height, greaterThan(250));
    await openTab(t, 'Chat');
    await openTab(t, 'Workers');
    expect(find.textContaining('7 steps', findRichText: true), findsWidgets); // still expanded
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('squad: a cancelled worker reads Stopped, not Failed', (t) async {
    final snap = cloneMap(fixture('snapshot_running'));
    final workers = ((snap['active_session'] as Map<String, dynamic>)['active_workers'] as List);
    (workers[1] as Map<String, dynamic>)['status'] = 'cancelled';
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, snap);
    await openTab(t, 'Workers');
    expect(find.text('Stopped'), findsOneWidget);
    expect(find.text('Failed'), findsNothing);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('squad: empty state', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_idle'));
    await openTab(t, 'Workers');
    expect(find.text('No workers yet.'), findsOneWidget);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('squad: legacy desktop shows basic cards only', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, samples.legacySnapshot(running: true));
    await openTab(t, 'Workers');
    expect(find.text('Coder #1'), findsOneWidget);
    expect(find.text('working'), findsOneWidget); // plain preview
    expect(find.textContaining('Update Mu on the desktop'), findsOneWidget);
    expect(find.textContaining('steps', findRichText: true), findsNothing);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('squad: stop asks first, then sends cancel_worker with worker and session id', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await openTab(t, 'Workers');
    await openTab(t, 'Coder #1');
    final stop = find.text('Stop');
    await t.scrollUntilVisible(stop, 200, scrollable: find.descendant(of: find.byType(SquadScreen), matching: find.byType(Scrollable)).first);
    await t.ensureVisible(stop);
    await settle(t);
    await t.tap(stop);
    await settle(t);
    expect(find.text('Stop Coder?'), findsOneWidget);
    expect(rig.fake.sentOf('cancel_worker'), isEmpty);
    // cancel keeps everything as it was
    await t.tap(find.text('Cancel'));
    await settle(t);
    expect(rig.fake.sentOf('cancel_worker'), isEmpty);
    await t.tap(stop);
    await settle(t);
    await t.tap(find.text('Stop worker'));
    await settle(t);
    final sent = rig.fake.sentOf('cancel_worker');
    expect(sent, hasLength(1));
    expect(sent.single.params['worker_id'], 'w1');
    expect(sent.single.params['session_id'], isNotEmpty);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('squad: recent actions expand', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await openTab(t, 'Workers');
    expect(find.text('src/file6.rs', findRichText: true), findsNothing);
    await t.tap(find.text('Coder #1'));
    await settle(t);
    final recent = find.textContaining('Recent');
    await t.scrollUntilVisible(recent, 200, scrollable: find.descendant(of: find.byType(SquadScreen), matching: find.byType(Scrollable)).first);
    await t.tap(recent.first);
    await settle(t);
    expect(find.textContaining('src/file6.rs', findRichText: true), findsWidgets);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('worker output reader: loads worker_output, selectable, truncated banner', (t) async {
    final rig = Rig();
    rig.fake.responder = (action, params) => action == 'worker_output'
        ? const Reply(ok: true, data: {'ok': true, 'text': '# Heading\n\nfull output text', 'truncated': true})
        : null;
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await openTab(t, 'Workers');
    await openTab(t, 'Coder #1');
    final btn = find.text('View output').last;
    await t.scrollUntilVisible(btn, 200, scrollable: find.descendant(of: find.byType(SquadScreen), matching: find.byType(Scrollable)).first);
    await t.tap(btn);
    await settle(t);
    expect(rig.fake.sentOf('worker_output').single.params['worker_id'], 'w1');
    expect(find.textContaining('full output text', findRichText: true), findsOneWidget);
    expect(find.byType(SelectionArea), findsOneWidget);
    expect(find.textContaining('only the last part'), findsOneWidget);
    expect(find.bySemanticsLabel('Copy output'), findsOneWidget);
    expectNoException(t);
    await t.tap(find.byIcon(Icons.arrow_back_rounded));
    await settle(t);
    await rig.shutdown(t);
  });

  testWidgets('worker output reader: unsupported desktop falls back to the latest part', (t) async {
    final rig = Rig();
    rig.fake.responder = (action, params) =>
        action == 'worker_output' ? const Reply(ok: false, error: 'Unknown remote action: worker_output') : null;
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await openTab(t, 'Workers');
    await openTab(t, 'Coder #1');
    final btn = find.text('View output').last;
    await t.scrollUntilVisible(btn, 200, scrollable: find.descendant(of: find.byType(SquadScreen), matching: find.byType(Scrollable)).first);
    await t.tap(btn);
    await settle(t);
    expect(find.textContaining('cannot send the full output'), findsOneWidget);
    expect(find.textContaining('Editing src/ui/settings.rs', findRichText: true), findsWidgets);
    expectNoException(t);
    await rig.shutdown(t);
  });
}
