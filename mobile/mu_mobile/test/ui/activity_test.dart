import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/ui/material.dart';
import 'package:mu_mobile/ui/screens/squad_screen.dart';
import 'package:mu_mobile/ui/widgets/timeline.dart';

import '../support/samples.dart' as samples;
import 'support/harness.dart';

Future<void> openTab(WidgetTester t, String label) async {
  await t.tap(find.descendant(of: find.byType(TabBar), matching: find.byTooltip(label)));
  await settle(t);
}

Finder tabList() => find.descendant(of: find.byType(SquadScreen), matching: find.byType(Scrollable)).first;

Map<String, dynamic> withManyTools() {
  final m = cloneMap(fixture('snapshot_running'));
  final a = (m['active_session'] as Map<String, dynamic>)['activity'] as Map<String, dynamic>;
  a['tools'] = [
    for (var i = 0; i < 12; i++)
      {'track': i % 3, 'verb': 'Read', 'target': 'src/f$i.rs', 'start_ms': 100 * i, 'end_ms': 100 * i + 50},
  ];
  return m;
}

void main() {
  for (final scale in [1.0, 1.3]) {
    testWidgets('activity: running snapshot renders at 360x740, text scale $scale', (t) async {
      final rig = Rig();
      await pumpApp(t, rig, textScale: scale);
      await rig.connect(t, fixture('snapshot_running'));
      await openTab(t, 'Workers');
      expectNoException(t);
      await t.scrollUntilVisible(find.byType(TimelineView), 300, scrollable: tabList());
      await t.pump();
      expect(find.text('TIMELINE'), findsOneWidget);
      expect(find.text('Orchestrator'), findsWidgets);
      expect(find.text('Coder'), findsWidgets);
      expect(find.text('Tester'), findsWidgets);
      expect(find.byType(TimelineView), findsOneWidget);
      expect(find.textContaining('Failed'), findsOneWidget);
      // the lead lane is selected first: its split is shown
      expect(find.textContaining('Tools', findRichText: true), findsNWidgets(2));
      await rig.shutdown(t);
    });
  }

  testWidgets('activity: tapping a lane toggles its split', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await openTab(t, 'Workers');
    await t.scrollUntilVisible(find.byType(TimelineView), 300, scrollable: tabList());
    await t.pump();
    await t.tap(find.descendant(of: find.byType(TimelineView), matching: find.text('Orchestrator')).first);
    await settle(t);
    expect(find.textContaining('Tools', findRichText: true), findsOneWidget);
    await t.tap(find.descendant(of: find.byType(TimelineView), matching: find.text('Coder')).first);
    await settle(t);
    expect(find.textContaining('Tools', findRichText: true), findsNWidgets(2));
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('activity: tool list is newest first and collapses to 8', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, withManyTools());
    await openTab(t, 'Workers');
    final more = find.text('Show 4 more');
    await t.scrollUntilVisible(more, 300, scrollable: tabList());
    expect(find.textContaining('src/f11.rs', findRichText: true), findsOneWidget);
    expect(find.textContaining('src/f3.rs', findRichText: true), findsNothing);
    await t.ensureVisible(more);
    await settle(t);
    await t.tap(more);
    await settle(t);
    await t.scrollUntilVisible(find.text('Show fewer'), 300, scrollable: tabList());
    expect(find.textContaining('src/f0.rs', findRichText: true), findsOneWidget);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('activity: running tool is marked, empty and legacy states', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await openTab(t, 'Workers');
    await t.scrollUntilVisible(find.text('running'), 300, scrollable: tabList());
    expect(find.text('running'), findsWidgets);
    final id = rig.core.store.sessionId;
    Map<String, dynamic> now(Map<String, dynamic> snap) {
      final m = cloneMap(snap);
      (m['active_session'] as Map<String, dynamic>)['id'] = id;
      m['active_session_id'] = id;
      m['sessions'] = fixture('snapshot_running')['sessions'];
      return m;
    }

    await rig.emit(t, now(fixture('snapshot_idle')));
    expect(find.byType(TimelineView), findsNothing);
    expect(find.text('No workers yet.'), findsOneWidget);
    await rig.emit(t, now(samples.legacySnapshot(running: false)));
    expect(find.byType(TimelineView), findsNothing);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('activity: reduce motion renders without animation controllers running', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    t.platformDispatcher.accessibilityFeaturesTestValue = const FakeAccessibilityFeatures(disableAnimations: true);
    addTearDown(t.platformDispatcher.clearAccessibilityFeaturesTestValue);
    await rig.connect(t, fixture('snapshot_running'));
    await openTab(t, 'Workers');
    expectNoException(t);
    await rig.shutdown(t);
  });
}
