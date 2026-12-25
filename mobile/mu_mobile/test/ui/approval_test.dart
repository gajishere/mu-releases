import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';
import 'package:mu_mobile/ui/material.dart';
import 'package:mu_mobile/ui/widgets/approval_card.dart';
import 'package:mu_mobile/ui/widgets/composer.dart';
import 'package:mu_mobile/ui/widgets/common.dart';

import 'support/harness.dart';

Future<void> tapAsync(WidgetTester t, Finder f) async {
  await t.runAsync(() async {
    await t.tap(f);
    await Future<void>.delayed(const Duration(milliseconds: 20));
  });
  await t.pump();
}

/// Lets the 700 ms "arming" delay of a fresh approval card run out.
Future<void> arm(WidgetTester t) => t.pump(const Duration(milliseconds: 800));

Rect rectOf(WidgetTester t, String label) => t.getRect(find.widgetWithText(MuButton, label));

void main() {
  Future<Rig> open(
    WidgetTester t, {
    Reply? Function(String, Map<String, dynamic>)? responder,
    Map<String, dynamic>? snapshot,
    double textScale = 1.3,
  }) async {
    final rig = Rig();
    rig.fake.responder = responder;
    await pumpApp(t, rig, textScale: textScale);
    await rig.connect(t, snapshot ?? fixture('snapshot_approval'));
    await arm(t);
    return rig;
  }

  Map<String, dynamic> withApproval(void Function(Map<String, dynamic> a) edit) {
    final snap = cloneMap(fixture('snapshot_approval'));
    edit((snap['active_session'] as Map<String, dynamic>)['pending_approval'] as Map<String, dynamic>);
    return snap;
  }

  testWidgets('Approve is out of reach until the command has been scrolled past, for every new request', (t) async {
    Map<String, dynamic> ask(String id, String cmd) => withApproval((a) => a
      ..['id'] = id
      ..['dangerous'] = false
      ..['command'] = cmd);
    final rig = Rig();
    await pumpApp(t, rig, size: const Size(360, 640), textScale: 1.8);
    t.view.viewInsets = FakeViewPadding(bottom: 160 * t.view.devicePixelRatio);
    addTearDown(t.view.resetViewInsets);
    await rig.connect(t, ask('r1', 'rm first.txt'));
    await arm(t);
    expect(find.text('Approve').hitTestable(), findsNothing);
    await t.ensureVisible(find.text('Approve'));
    await settle(t);
    expect(find.text('Approve').hitTestable(), findsOneWidget);
    await rig.emit(t, ask('r2', 'rm second.txt'));
    await arm(t);
    expect(find.textContaining('rm second.txt', findRichText: true), findsOneWidget);
    expect(find.text('Approve').hitTestable(), findsNothing);
    await rig.shutdown(t);
  });

  testWidgets('dragging a long command to its end goes on to the answers', (t) async {
    final rig = Rig();
    await pumpApp(t, rig, size: const Size(360, 640), textScale: 1.8);
    t.view.viewInsets = FakeViewPadding(bottom: 160 * t.view.devicePixelRatio);
    addTearDown(t.view.resetViewInsets);
    final cmd = List.generate(12, (i) => 'echo line $i').join('\n');
    await rig.connect(t, withApproval((a) => a
      ..['dangerous'] = false
      ..['command'] = cmd));
    await arm(t);
    await t.ensureVisible(find.text(cmd));
    await settle(t);
    expect(find.text('Approve').hitTestable(), findsNothing);
    for (var i = 0; i < 12 && find.text('Approve').hitTestable().evaluate().isEmpty; i++) {
      final box = t.getRect(find.ancestor(of: find.text(cmd), matching: find.byType(Scrollbar)).first);
      final view = t.getRect(find.ancestor(of: find.byType(ApprovalCard), matching: find.byType(ListView)).first);
      final at = box.intersect(view);
      if (at.height < 8) break;
      await t.dragFrom(at.center, const Offset(0, -150));
      await settle(t);
    }
    expect(find.text('Approve').hitTestable(), findsOneWidget);
    await rig.shutdown(t);
  });

  for (final danger in [false, true]) {
    testWidgets('at large text the answers stack instead of breaking words (dangerous: $danger)', (t) async {
      final rig = await open(t, snapshot: withApproval((a) => a['dangerous'] = danger), textScale: 1.8);
      final deny = t.getRect(find.text('Deny')), approve = t.getRect(find.text(danger ? 'Approve anyway' : 'Approve'));
      // The safe answer sits lowest, under the thumb, for a dangerous command.
      expect(danger ? approve.bottom : deny.bottom, lessThan(danger ? deny.top : approve.top));
      expect(deny.height, lessThan(40), reason: 'on one line');
      await rig.shutdown(t);
    });
  }

  testWidgets('dangerous approval card shows command, treatment, origin row and no raw request id', (t) async {
    final rig = await open(t);
    expect(find.text('Dangerous command'), findsOneWidget);
    expect(find.text('Run a shell command'), findsOneWidget);
    expect(find.text('rm -rf build && cargo build --release'), findsOneWidget);
    expect(find.text('Requested by'), findsOneWidget);
    expect(find.textContaining('request req-7f3a'), findsNothing); // the raw id is gone
    expect(find.text('Deny'), findsOneWidget);
    expect(find.text('Approve anyway'), findsOneWidget);
    expect(find.text('Approve + bypass…'), findsNothing); // moved into "More"
    expect(find.textContaining('Approvals are off on the desktop'), findsOneWidget); // shell strip (bypass: true)
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('dangerous card: Deny is the wide primary on the right, "Approve anyway" the outline on the left', (t) async {
    final rig = await open(t);
    final deny = rectOf(t, 'Deny');
    final anyway = rectOf(t, 'Approve anyway');
    expect(deny.left, greaterThan(anyway.right));
    expect(deny.width, greaterThan(anyway.width * 0.7)); // 6:5 split so "Approve anyway" stays on one line
    expect(t.widget<MuButton>(find.widgetWithText(MuButton, 'Deny')).kind, MuButtonKind.primary);
    expect(t.widget<MuButton>(find.widgetWithText(MuButton, 'Approve anyway')).kind, MuButtonKind.dangerSoft);
    await rig.shutdown(t);
  });

  testWidgets('non-dangerous card: Approve is the wide primary on the right, Deny an outline on the left', (t) async {
    final rig = await open(t, snapshot: withApproval((a) => a['dangerous'] = false));
    expect(find.text('Dangerous command'), findsNothing);
    final deny = rectOf(t, 'Deny');
    final approve = rectOf(t, 'Approve');
    expect(approve.left, greaterThan(deny.right));
    expect(approve.width, greaterThan(deny.width * 1.4));
    expect(t.widget<MuButton>(find.widgetWithText(MuButton, 'Approve')).kind, MuButtonKind.primary);
    expect(t.widget<MuButton>(find.widgetWithText(MuButton, 'Deny')).kind, MuButtonKind.secondary);
    await rig.shutdown(t);
  });

  testWidgets('both buttons ignore taps for the first 700 ms of a new card, then work', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_approval'));
    await t.pump(const Duration(milliseconds: 100));
    await t.tap(find.text('Deny'), warnIfMissed: false);
    await t.tap(find.text('Approve anyway'), warnIfMissed: false);
    await t.pump();
    expect(rig.fake.sentOf('approve'), isEmpty);
    expect(t.widget<MuButton>(find.widgetWithText(MuButton, 'Deny')).armProgress, isNotNull);
    await t.pump(const Duration(milliseconds: 200));
    expect(t.widget<MuButton>(find.widgetWithText(MuButton, 'Deny')).armProgress, isNull);
    await tapAsync(t, find.text('Deny'));
    expect(rig.fake.sentOf('approve').single.params['approved'], false);
    await rig.shutdown(t);
  });

  testWidgets('an approval arriving mid-sentence keeps the text and the keyboard', (t) async {
    final idle = cloneMap(fixture('snapshot_approval'));
    (idle['active_session'] as Map<String, dynamic>)['pending_approval'] = null;
    final rig = await open(t, snapshot: idle);
    final field = find.descendant(of: find.byType(Composer), matching: find.byType(TextField));
    await t.showKeyboard(field);
    await t.enterText(field, 'half a sent');
    await rig.emit(t, fixture('snapshot_approval'));
    await t.pump();
    expect(find.text('Approve anyway'), findsOneWidget);
    expect(find.text('half a sent'), findsOneWidget);
    expect(t.testTextInput.isVisible, isTrue);
    await rig.shutdown(t);
  });

  testWidgets('a different approval id arms again', (t) async {
    final rig = await open(t);
    final next = withApproval((a) => a['id'] = 'req-second');
    await rig.emit(t, next);
    await t.pump(const Duration(milliseconds: 100));
    await t.tap(find.text('Deny'), warnIfMissed: false);
    await t.pump();
    expect(rig.fake.sentOf('approve'), isEmpty);
    await rig.shutdown(t);
  });

  testWidgets('Approve and Deny send request_id and the decision', (t) async {
    final rig = await open(t, snapshot: withApproval((a) => a['dangerous'] = false));
    await tapAsync(t, find.text('Approve'));
    var p = rig.fake.sentOf('approve').last.params;
    expect(p['request_id'], 'req-7f3a');
    expect(p['approved'], true);
    expect(p.containsKey('bypass'), isFalse);
    // after the desktop accepted, both buttons stay off until the card goes away
    expect(t.widget<MuButton>(find.widgetWithText(MuButton, 'Deny')).onPressed, isNull);
    expect(t.widget<MuButton>(find.widgetWithText(MuButton, 'Approve')).onPressed, isNull);
    await rig.shutdown(t);
  });

  testWidgets('Deny sends approved: false', (t) async {
    final rig = await open(t, snapshot: withApproval((a) => a['dangerous'] = false));
    await tapAsync(t, find.text('Deny'));
    final p = rig.fake.sentOf('approve').last.params;
    expect(p['approved'], false);
    expect(t.widget<MuButton>(find.widgetWithText(MuButton, 'Approve')).onPressed, isNull);
    await rig.shutdown(t);
  });

  testWidgets('a long command is wrapped, scrollable, with a "Show all N lines" expander', (t) async {
    final cmd = [for (var i = 1; i <= 14; i++) 'echo "step $i of the build pipeline"'].join('\n');
    final rig = await open(t, snapshot: withApproval((a) => a['command'] = cmd), textScale: 1);
    expect(find.text('Show all 14 lines'), findsOneWidget);
    final collapsed = t.getSize(find.text(cmd)).height;
    expect(t.widget<Text>(find.text(cmd)).softWrap, isTrue);
    await t.tap(find.text('Show all 14 lines'));
    await t.pump();
    expect(find.text('Show less'), findsOneWidget);
    expectNoException(t);
    await t.tap(find.text('Show less'));
    await t.pump();
    expect(find.text('Show all 14 lines'), findsOneWidget);
    expect(collapsed, greaterThan(0));
    await rig.shutdown(t);
  });

  testWidgets('a long single-line command wraps instead of scrolling sideways', (t) async {
    final cmd = List.filled(40, 'cargo build --release').join(' && ');
    final rig = await open(t, snapshot: withApproval((a) => a['command'] = cmd), textScale: 1);
    expect(t.widget<Text>(find.text(cmd)).softWrap, isTrue);
    expect(t.getSize(find.text(cmd)).width, lessThan(360));
    expect(find.text('Show full command'), findsOneWidget);
    await rig.shutdown(t);
  });

  testWidgets('"More" holds Approve and stop asking; the dialog names the danger; cancel sends nothing', (t) async {
    final rig = await open(t);
    await t.ensureVisible(find.byIcon(Icons.more_horiz_rounded));
    await t.pump();
    await t.tap(find.byIcon(Icons.more_horiz_rounded));
    await settle(t);
    await t.tap(find.text('Approve and stop asking…'));
    await settle(t);
    expect(find.text('Approve and stop asking?'), findsOneWidget);
    expect(find.textContaining('flagged this command as dangerous'), findsOneWidget);
    expect(find.textContaining('ALL'), findsOneWidget);
    expect(find.textContaining('switch them on again'), findsOneWidget);
    await t.tap(find.text('Cancel'));
    await settle(t);
    expect(rig.fake.sentOf('approve'), isEmpty);

    await t.ensureVisible(find.byIcon(Icons.more_horiz_rounded));
    await t.pump();
    await t.tap(find.byIcon(Icons.more_horiz_rounded));
    await settle(t);
    await t.tap(find.text('Approve and stop asking…'));
    await settle(t);
    await tapAsync(t, find.text('Approve and stop asking'));
    await settle(t);
    final p = rig.fake.sentOf('approve').single.params;
    expect(p['request_id'], 'req-7f3a');
    expect(p['approved'], true);
    expect(p['bypass'], true);
    expect(p['bypass_confirmed'], true);
    await rig.shutdown(t);
  });

  testWidgets('offline: card buttons are disabled with the reconnecting line; no snackbar, no tap goes out', (t) async {
    final rig = await open(t);
    await rig.status(t, 'disconnected', kind: 'network', error: 'gone');
    expect(find.text('Reconnecting — this may already be handled on the desktop'), findsOneWidget);
    expect(t.widget<MuButton>(find.widgetWithText(MuButton, 'Deny')).onPressed, isNull);
    expect(t.widget<MuButton>(find.widgetWithText(MuButton, 'Approve anyway')).onPressed, isNull);
    await t.tap(find.text('Deny'), warnIfMissed: false);
    await t.pump();
    expect(rig.fake.sentOf('approve'), isEmpty);
    await rig.shutdown(t);
  });

  testWidgets('screen reader label carries command, origin and the dangerous flag', (t) async {
    final handle = t.ensureSemantics();
    final rig = await open(t, snapshot: withApproval((a) => a['origin'] = 'Worker: Coder'));
    expect(
      find.bySemanticsLabel(RegExp(r'Dangerous\. Approval needed: Run a shell command\. Command: rm -rf build.*Requested by Worker: Coder')),
      findsOneWidget,
    );
    handle.dispose();
    await rig.shutdown(t);
  });

  for (final c in {
    'stale_approval': 'already expired',
    'approval_too_fresh': 'just appeared',
    'session_mismatch': 'switched sessions',
  }.entries) {
    testWidgets('reply ${c.key} shows a human message once, inline', (t) async {
      final rig = await open(t, responder: (a, p) => a == 'approve' ? Reply.failure(c.key) : null);
      await tapAsync(t, find.text('Deny'));
      expect(find.textContaining(c.value), findsOneWidget); // inline only: no second copy in a snackbar
      expect(find.byType(SnackBar), findsNothing);
      expect(find.text('Deny'), findsOneWidget); // still actionable
      await rig.shutdown(t);
    });
  }

  testWidgets('bypass_needs_confirm reply opens the confirmation and re-sends confirmed', (t) async {
    var calls = 0;
    final rig = await open(t, snapshot: withApproval((a) => a['dangerous'] = false), responder: (a, p) {
      if (a != 'approve') return null;
      calls++;
      return calls == 1 ? Reply.failure('bypass_needs_confirm') : null;
    });
    await tapAsync(t, find.text('Approve'));
    await settle(t);
    expect(find.text('Approve and stop asking?'), findsOneWidget);
    expect(find.textContaining('flagged this command as dangerous'), findsNothing);
    await tapAsync(t, find.text('Approve and stop asking'));
    await settle(t);
    final p = rig.fake.sentOf('approve').last.params;
    expect(p['bypass'], true);
    expect(p['bypass_confirmed'], true);
    await rig.shutdown(t);
  });

  testWidgets('queued approvals and origin are shown', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    final snap = fixture('snapshot_approval');
    final a = snap['active_session'] as Map<String, dynamic>;
    (a['pending_approval'] as Map<String, dynamic>)['origin'] = 'Worker: Coder';
    a['pending_approval_queued'] = 2;
    await rig.connect(t, snap);
    expect(find.text('+2 waiting'), findsOneWidget);
    expect(find.textContaining('Worker: Coder'), findsOneWidget);
    await rig.shutdown(t);
  });
}
