import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';
import 'package:mu_mobile/ui/material.dart';
import 'package:mu_mobile/ui/screens/models_screen.dart';
import 'package:mu_mobile/ui/widgets/composer.dart';

import '../support/samples.dart' as samples;
import 'support/harness.dart';

Future<void> openMenu(WidgetTester t) async {
  await t.tap(find.byIcon(Icons.more_vert_rounded));
  await settle(t);
}

Future<void> openModels(WidgetTester t) async {
  unawaited(ModelsScreen.open(t.element(find.byType(TabBar))));
  await settle(t);
}

Map<String, dynamic> withQuotas(Map<String, dynamic> m) {
  final c = cloneMap(m);
  c['quotas'] = {
    'claude': {
      'five_hour': {'used_pct': 42.0, 'reset': '1h 2m'},
      'weekly': {'used_pct': 91.5, 'reset': '3d'},
      'plan': 'Max',
    },
    'codex': {
      'five_hour': {'used_pct': 12.0, 'reset': '4h'},
      'weekly': null,
      'plan': 'Pro',
    },
    'gemini': null,
    'grok': {
      'five_hour': null,
      'monthly': {'used_pct': 37.0, 'reset': '9d'},
      'plan': 'SuperGrok',
    },
  };
  return c;
}

Map<String, dynamic> idle(Map<String, dynamic> m) {
  final c = cloneMap(m);
  c['running'] = false;
  return c;
}

Reply catalogReply() => Reply(ok: true, data: (fixture('replies')['models'] as Map).cast<String, dynamic>());

void main() {
  for (final scale in [1.0, 2.0]) {
    testWidgets('usage: every provider with its windows, text scale $scale', (t) async {
      final rig = Rig();
      await pumpApp(t, rig, textScale: scale);
      await rig.connect(t, withQuotas(fixture('snapshot_running')), open: false);
      await t.tap(find.byIcon(Icons.speed_rounded));
      await settle(t);
      expectNoException(t);
      expect(find.text('Max'), findsOneWidget);
      expect(find.text('42% used'), findsOneWidget);
      expect(find.text('Resets in 1h 2m'), findsOneWidget);
      await t.scrollUntilVisible(find.textContaining('No usage meter'), 200, scrollable: find.byType(Scrollable).last);
      await t.scrollUntilVisible(find.text('37% used'), 200, scrollable: find.byType(Scrollable).last);
      expect(find.text('Monthly'), findsOneWidget);
      expect(find.text('SuperGrok'), findsOneWidget);
      expectNoException(t);
      await rig.shutdown(t);
    });
  }

  testWidgets('session menu: context, plan mode, models; an older desktop hides what it lacks', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    // A desktop from before Research on the phone: Plan is a switch.
    final before = idle(fixture('snapshot_running'));
    before['caps'] = [for (final c in before['caps'] as List) if (c != 'modes') c];
    await rig.connect(t, before);
    await openMenu(t);
    expect(find.text('Context'), findsOneWidget);
    expect(find.text('Models'), findsOneWidget);
    await t.tap(find.text('Plan mode'));
    await settle(t);
    expect(rig.fake.sentOf('set_plan_mode').single.params['session_id'], isNotEmpty);
    await t.binding.handlePopRoute();
    await settle(t);
    await rig.emit(t, samples.legacySnapshot(running: false));
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('session menu: compact asks first, then sends compact with the session id', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, idle(fixture('snapshot_running')));
    await openMenu(t);
    await t.tap(find.text('Compact conversation'));
    await settle(t);
    expect(find.text('Compact this conversation?'), findsOneWidget);
    await t.tap(find.text('Cancel'));
    await settle(t);
    expect(rig.fake.sentOf('compact'), isEmpty);
    await openMenu(t);
    await t.tap(find.text('Compact conversation'));
    await settle(t);
    await t.tap(find.text('Compact'));
    await settle(t);
    expect(rig.fake.sentOf('compact').single.params['session_id'], isNotEmpty);
    expect(find.text('Compacting on the desktop.'), findsOneWidget);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('session menu: compact is off during a run; a refusal is shown', (t) async {
    final rig = Rig();
    rig.fake.responder = (a, p) => a == 'compact' ? const Reply(ok: false, error: 'run_active') : null;
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await openMenu(t);
    expect(find.text('Available when the run ends'), findsOneWidget);
    await t.tap(find.text('Compact conversation'));
    await settle(t);
    expect(find.text('Compact this conversation?'), findsNothing);
    await t.binding.handlePopRoute();
    await settle(t);
    // Typed instead: the desktop decides.
    await t.enterText(find.descendant(of: find.byType(Composer), matching: find.byType(TextField)), '/compact');
    await t.pump();
    await t.tap(find.byIcon(Icons.arrow_upward_rounded));
    await settle(t);
    await t.tap(find.text('Compact'));
    await settle(t);
    expect(find.textContaining('A run is active'), findsOneWidget);
    expect(rig.fake.sentOf('send_prompt'), isEmpty);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('models: change model / effort sends set_stage_model', (t) async {
    final rig = Rig();
    rig.fake.responder = (a, p) => switch (a) {
          'models' => catalogReply(),
          'set_stage_model' => const Reply(ok: true, data: {'ok': true}),
          _ => null,
        };
    await pumpApp(t, rig);
    await rig.connect(t, idle(fixture('snapshot_running')));
    await openModels(t);
    final row = find.bySemanticsLabel(RegExp('^Worker: Claude Sonnet 5.6'));
    await t.scrollUntilVisible(row, 200, scrollable: find.byType(Scrollable).last);
    await t.ensureVisible(row);
    await settle(t);
    await t.tap(row);
    await settle(t);
    expect(find.text('Model and effort'), findsOneWidget);
    await t.tap(find.text('Claude Haiku 5.5'));
    await settle(t);
    await t.tap(find.text('High').last);
    await settle(t);
    await t.tap(find.text('Save'));
    await settle(t);
    final s = rig.fake.sentOf('set_stage_model').single.params;
    expect(s['stage'], 1);
    expect(s['model_id'], 'haiku');
    expect(s['effort'], 'high');
    expect(s['session_id'], isNotEmpty);
    expect(find.text('Model and effort'), findsNothing);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('models: a desktop refusal is shown inside the sheet', (t) async {
    final rig = Rig();
    rig.fake.responder = (a, p) => switch (a) {
          'models' => catalogReply(),
          'set_stage_model' => const Reply(ok: false, error: 'run_active'),
          _ => null,
        };
    await pumpApp(t, rig);
    await rig.connect(t, idle(fixture('snapshot_running')));
    await openModels(t);
    final row = find.bySemanticsLabel(RegExp('^Worker: Claude Sonnet 5.6'));
    await t.scrollUntilVisible(row, 200, scrollable: find.byType(Scrollable).last);
    await t.ensureVisible(row);
    await settle(t);
    await t.tap(row);
    await settle(t);
    await t.tap(find.text('Claude Fable 5.2'));
    await settle(t);
    await t.tap(find.text('Save'));
    await settle(t);
    expect(find.textContaining('A run is active'), findsOneWidget);
    expect(find.text('Model and effort'), findsOneWidget);
    await rig.shutdown(t);
  });

  testWidgets('models: stage rows are locked with an explanation while a run is active', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await openModels(t);
    final note = find.textContaining('Models can only be changed between runs');
    await t.scrollUntilVisible(note, 200, scrollable: find.byType(Scrollable).last);
    await t.ensureVisible(find.bySemanticsLabel(RegExp('^Worker: Claude Sonnet 5.6')));
    await settle(t);
    await t.tap(find.bySemanticsLabel(RegExp('^Worker: Claude Sonnet 5.6')));
    await settle(t);
    expect(find.text('Model and effort'), findsNothing);
    expect(rig.fake.sentOf('models'), isEmpty);
    expectNoException(t);
    await rig.shutdown(t);
  });
}
