import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/ui/material.dart';
import 'package:mu_mobile/ui/screens/models_screen.dart';
import 'package:mu_mobile/ui/screens/squad_screen.dart';
import 'package:mu_mobile/ui/squad_logic.dart';
import 'package:mu_mobile/ui/widgets/timeline.dart';
import 'package:mu_mobile/ui/theme.dart';
import 'package:mu_mobile/ui/widgets/common.dart';
import 'package:mu_mobile/ui/widgets/worker_card.dart';

import 'support/harness.dart';

Future<void> openTab(WidgetTester t, String label) async {
  await t.tap(find.descendant(of: find.byType(TabBar), matching: find.byTooltip(label)));
  await settle(t);
}

void main() {
  test('usage thresholds are shared: calm below 65, warn from 65, hot from 85', () {
    expect(usageLevel(12), UsageLevel.calm);
    expect(usageLevel(64.9), UsageLevel.calm);
    expect(usageLevel(65), UsageLevel.warn);
    expect(usageLevel(84.9), UsageLevel.warn);
    expect(usageLevel(85), UsageLevel.hot);
    expect(usageColor(10), MuColors.ink2);
    expect(usageColor(70), MuColors.warn);
    expect(usageColor(90), MuColors.danger);
  });

  test('a cancelled worker is "stopped", not "failed"', () {
    expect(workerStatus('cancelled'), 'stopped');
    expect(workerStatus('failed'), 'failed');
  });

  testWidgets('limits: a locked model row stays full contrast and explains itself when tapped', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    unawaited(ModelsScreen.open(t.element(find.byType(TabBar))));
    await settle(t);
    final row = find.text('Claude Sonnet 5.5');
    await t.scrollUntilVisible(row, 200, scrollable: find.byType(Scrollable).last);
    await t.ensureVisible(row);
    await settle(t);
    await t.tap(row);
    await settle(t);
    expect(find.text('Models change between runs'), findsOneWidget);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('bypass strip: visible text and semantics both say "Turn on approvals"', (t) async {
    final sem = t.ensureSemantics();
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, cloneMap(fixture('snapshot_running'))..['bypass'] = true);
    expect(find.text('Approvals are off on the desktop'), findsOneWidget);
    expect(find.text('Turn on'), findsOneWidget);
    await t.pump(const Duration(milliseconds: 100));
    expect(find.bySemanticsLabel(RegExp('Turn on approvals')), findsWidgets);
    sem.dispose();
    await rig.shutdown(t);
  });

  testWidgets('timeline lanes announce their split; text scale 2.0 does not overflow', (t) async {
    final sem = t.ensureSemantics();
    final rig = Rig();
    await pumpApp(t, rig, textScale: 2.0);
    await rig.connect(t, fixture('snapshot_running'));
    await openTab(t, 'Workers');
    await t.scrollUntilVisible(find.byType(TimelineView), 300, scrollable: find.descendant(of: find.byType(SquadScreen), matching: find.byType(Scrollable)).first);
    await t.pump();
    expect(find.bySemanticsLabel(RegExp(r'Model [\d.]+m?s')), findsWidgets);
    expectNoException(t);
    sem.dispose();
    await rig.shutdown(t);
  });

  testWidgets('visited tabs stay mounted offstage', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await openTab(t, 'Workers');
    await t.tap(find.text('Coder #1'));
    await settle(t);
    await openTab(t, 'Chat');
    expect(find.byType(WorkerCard), findsNothing); // not painted ...
    expect(find.byType(WorkerCard, skipOffstage: false), findsWidgets); // ... but alive
    await openTab(t, 'Workers');
    expect(find.textContaining('7 steps', findRichText: true), findsWidgets);
    await rig.shutdown(t);
  });

  testWidgets('offline: worker clocks freeze and say "paused"', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await openTab(t, 'Workers');
    await rig.status(t, 'disconnected', kind: 'network', error: 'gone');
    expect(find.textContaining('paused', findRichText: true), findsWidgets);
    String clockTexts() => [
          for (final w in t.widgetList<Text>(find.byType(Text)))
            if (RegExp(r'\d+:\d\d').hasMatch(w.data ?? w.textSpan?.toPlainText() ?? '')) w.data ?? w.textSpan!.toPlainText(),
        ].join('|');
    final before = clockTexts();
    await t.pump(const Duration(seconds: 3));
    expect(clockTexts(), before);
    await rig.shutdown(t);
  });

  testWidgets('a quiet link says it went quiet, not that the ticket expired', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await rig.status(t, 'disconnected', kind: 'stale', error: 'no data for 20s');
    expect(find.textContaining('Connection went quiet'), findsWidgets);
    expect(find.textContaining('(gone)'), findsNothing);
    await rig.shutdown(t);
  });

  testWidgets('settings: forget sits below About, with its consequence; no capability dump', (t) async {
    final rig = Rig();
    await pumpApp(t, rig, textScale: 2.0);
    await rig.connect(t, fixture('snapshot_running'), open: false);
    await t.tap(find.byIcon(Icons.settings_outlined).first);
    await settle(t);
    final forget = find.text('Forget this desktop');
    await t.scrollUntilVisible(forget, 300, scrollable: find.byType(Scrollable).last);
    await t.scrollUntilVisible(find.text("You'll need to scan a new QR code."), 100, scrollable: find.byType(Scrollable).last);
    expect(find.text('Features'), findsNothing);
    expectNoException(t);
    await rig.shutdown(t);
  });
}
