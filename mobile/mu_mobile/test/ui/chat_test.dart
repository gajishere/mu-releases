import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';
import 'package:mu_mobile/ui/material.dart';
import 'package:mu_mobile/ui/markdown/markdown_view.dart';
import 'package:mu_mobile/ui/widgets/common.dart';
import 'package:mu_mobile/ui/widgets/pressable.dart';
import 'package:mu_mobile/ui/widgets/composer.dart';
import 'package:mu_mobile/ui/widgets/checklist_card.dart';
import 'package:mu_mobile/ui/widgets/entry_rows.dart';
import 'package:mu_mobile/ui/widgets/session_drawer.dart';

import 'support/harness.dart';

Finder composerField() => find.descendant(of: find.byType(Composer), matching: find.byType(TextField));

void main() {
  testWidgets('TalkBack: a button is its own stop, apart from the text next to it', (t) async {
    final handle = t.ensureSemantics();
    await t.pumpWidget(MaterialApp(
      home: GestureDetector(
        onLongPress: () {},
        child: Column(children: [const Text('1 file changed'), MuButton(label: 'Review', onPressed: () {})]),
      ),
    ));
    expect(t.getSemantics(find.text('1 file changed')).label, '1 file changed');
    expect(find.bySemanticsLabel('Review'), findsOneWidget);
    handle.dispose();
  });

  testWidgets('renders snapshot_running at 360x740 without exceptions', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    expect(find.text('Refactor settings page'), findsOneWidget);
    expect(find.textContaining('Claude Opus 5.6'), findsWidgets); // model chain + turn header
    expect(find.textContaining('Waiting for workers'), findsOneWidget); // the one status line, in the header
    expect(find.text('Steps'), findsOneWidget);
    for (final tab in ['Chat', 'Workers', 'Changes']) {
      expect(find.byTooltip(tab), findsOneWidget);
    }
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('renders snapshot_running at text scale 1.3 without overflow', (t) async {
    final rig = Rig();
    await pumpApp(t, rig, textScale: 1.3);
    await rig.connect(t, fixture('snapshot_running'));
    await t.tap(find.text('Steps')); // the checklist too
    await settle(t);
    expect(find.textContaining('Run the tests'), findsOneWidget);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('all steps: however many there are, Close stays on screen and works', (t) async {
    final snap = cloneMap(fixture('snapshot_running'));
    (snap['active_session'] as Map<String, dynamic>)['checklist'] = [
      for (var i = 0; i < 40; i++) {'title': 'Step number $i with a title that needs two lines on a phone', 'status': i < 3 ? 'done' : 'pending'},
    ];
    for (final size in const [Size(360, 740), Size(360, 480)]) {
      final rig = Rig();
      await pumpApp(t, rig, size: size, textScale: 1.3);
      await rig.connect(t, snap);
      final close = find.byIcon(Icons.close_rounded).hitTestable();
      await t.tap(find.text('Steps'));
      await settle(t);
      expect(close, findsOneWidget);
      // Dragged up and scrolled far down: still there.
      await t.drag(find.textContaining('Step number 1 ').last, const Offset(0, -400));
      await settle(t);
      await t.drag(find.byType(CustomScrollView).last, const Offset(0, -900));
      await settle(t);
      expect(close, findsOneWidget);
      await t.tap(close);
      await settle(t);
      expect(find.byType(StepsSheet), findsNothing);
      expectNoException(t);
      await rig.shutdown(t);
    }
  });

  testWidgets('the title opens the other sessions; Back closes them, a tap switches', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_idle'));
    final drawer = find.byType(SessionDrawer).hitTestable();
    await t.tap(find.bySemanticsLabel(RegExp('Switch session')).first);
    await settle(t);
    expect(find.descendant(of: find.byType(SessionDrawer), matching: find.text('Sessions')).hitTestable(), findsOneWidget);
    await t.binding.handlePopRoute();
    await settle(t);
    expect(drawer, findsNothing);
    expect(composerField(), findsOneWidget); // still in the session
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('every other tab renders from the fixture', (t) async {
    final rig = Rig();
    await pumpApp(t, rig, textScale: 1.3);
    await rig.connect(t, fixture('snapshot_running'));
    for (final label in ['Workers', 'Changes', 'Chat']) {
      await t.tap(find.descendant(of: find.byType(TabBar), matching: find.byTooltip(label)));
      await t.pump();
      expectNoException(t);
    }
    await rig.shutdown(t);
  });

  testWidgets('typing in the composer does not rebuild transcript rows or reparse markdown', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    final rows = EntryRow.debugBuilds;
    final parses = MarkdownView.debugParseCount;
    expect(rows, greaterThan(0));
    await t.enterText(composerField(), 'h');
    await t.pump();
    await t.enterText(composerField(), 'hello there');
    await t.pump();
    expect(EntryRow.debugBuilds, rows);
    expect(MarkdownView.debugParseCount, parses);
    await rig.shutdown(t);
  });

  testWidgets('a long chat opens at its end without building every message, and scrolls to the first', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    final snap = fixture('snapshot_idle');
    (snap['active_session'] as Map<String, dynamic>)['entries'] = [
      for (var i = 0; i < 20; i++) ...[
        {'kind': 'prompt', 'id': 'p$i', 'text': 'Question $i', 'time': '10:00'},
        {'kind': 'turn', 'id': 't$i', 'role': 'Lead', 'model': 'm', 'body': 'Answer $i. ${'Some words of the reply. ' * 60}', 'duration': '1s'},
      ],
    ];
    final rows = EntryRow.debugBuilds;
    await rig.connect(t, snap);
    await settle(t);
    expect(EntryRow.debugBuilds - rows, inInclusiveRange(1, 20));
    final at = t.state<ScrollableState>(
        find.descendant(of: find.byType(CustomScrollView), matching: find.byType(Scrollable)).first).position;
    expect(at.pixels, at.maxScrollExtent);
    for (var i = 0; i < 200 && find.text('Question 0').evaluate().isEmpty; i++) {
      await t.drag(find.byType(CustomScrollView), const Offset(0, 400));
      await t.pump();
    }
    expect(find.text('Question 0'), findsOneWidget);
    await rig.shutdown(t);
  });

  testWidgets('a streaming update rebuilds only the changed row', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    final snap = fixture('snapshot_running');
    await rig.connect(t, snap);
    final rows = EntryRow.debugBuilds;
    final next = cloneMap(snap);
    final entries = (next['active_session'] as Map<String, dynamic>)['entries'] as List;
    (entries[1] as Map<String, dynamic>)['body'] = 'I will split the page into three components, step by step.';
    await rig.emit(t, next);
    await settle(t);
    expect(EntryRow.debugBuilds - rows, 1);
    expect(find.textContaining('step by step', findRichText: true), findsOneWidget);
    await rig.shutdown(t);
  });

  testWidgets('failed send keeps the draft and shows the desktop error', (t) async {
    final rig = Rig();
    rig.fake.responder = (action, params) => action == 'send_prompt' ? Reply.failure('timeout') : null;
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_idle'));
    await t.enterText(composerField(), 'run the tests');
    await t.pump();
    await t.runAsync(() async {
      await t.tap(find.byIcon(Icons.arrow_upward_rounded));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await t.pump();
    expect(rig.fake.sentOf('send_prompt').single.params['text'], 'run the tests');
    expect(find.text('run the tests'), findsOneWidget); // draft still in the field
    expect(find.textContaining('This may have been sent'), findsOneWidget);
    expect(find.textContaining('Your draft is kept'), findsOneWidget);

    // Now the desktop accepts: the draft is cleared only then.
    rig.fake.responder = (action, params) => null;
    await t.runAsync(() async {
      await t.tap(find.byIcon(Icons.arrow_upward_rounded));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await t.pump();
    expect(rig.fake.sentOf('send_prompt').length, 2);
    expect(t.widget<TextField>(composerField()).controller!.text, '');
    expect(find.textContaining('Your draft is kept'), findsNothing);
    await rig.shutdown(t);
  });

  testWidgets('while running Send waits for the step; holding it offers "Send now", which steers', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    expect(find.byIcon(Icons.stop_rounded), findsOneWidget);
    await t.enterText(composerField(), 'also add docs');
    await t.pump();
    await t.runAsync(() async {
      await t.tap(find.byIcon(Icons.arrow_upward_rounded));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await t.pump();
    expect(rig.fake.sentOf('send_prompt').single.params['steer'], false);

    await t.enterText(composerField(), 'stop that, do this instead');
    await t.pump();
    await t.longPress(find.byIcon(Icons.arrow_upward_rounded));
    await settle(t);
    await t.runAsync(() async {
      await t.tap(find.text('Send now'));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await t.pump();
    expect(rig.fake.sentOf('send_prompt').last.params['steer'], true);
    await rig.shutdown(t);
  });

  testWidgets('Stop needs an inline confirmation and sits 16 dp or more away from Send', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    Rect target(IconData i) => t.getRect(find.ancestor(of: find.byIcon(i), matching: find.byType(Pressable)).first);
    final stop = target(Icons.stop_rounded);
    final send = target(Icons.arrow_upward_rounded);
    expect(send.left - stop.right, greaterThanOrEqualTo(16)); // >= 16 dp between the two hit targets

    await t.tap(find.byIcon(Icons.stop_rounded));
    await settle(t);
    expect(rig.fake.sentOf('stop'), isEmpty); // first tap only asks
    expect(find.text('Stop now?'), findsOneWidget);
    await t.tap(find.text('Cancel'));
    await settle(t);
    expect(find.text('Stop now?'), findsNothing);
    expect(rig.fake.sentOf('stop'), isEmpty);

    await t.tap(find.byIcon(Icons.stop_rounded));
    await settle(t);
    await t.runAsync(() async {
      await t.tap(find.widgetWithText(MuButton, 'Stop'));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await t.pump();
    expect(rig.fake.sentOf('stop'), hasLength(1));
    expect(find.text('Stop now?'), findsNothing);
    await rig.shutdown(t);
  });

  testWidgets('while an approval is pending the composer collapses (no mode chips, no attach)', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_approval'));
    expect(find.text('Send now'), findsNothing);
    expect(find.text('Send after this step'), findsNothing);
    expect(find.byIcon(Icons.add_circle_outline_rounded), findsNothing);
    expect(composerField(), findsOneWidget);
    await rig.shutdown(t);
  });

  testWidgets('an approval closes the keyboard, but not over a message being written', (t) async {
    for (final draft in ['', 'half a sentence']) {
      final asking = cloneMap(fixture('snapshot_idle'));
      (asking['active_session'] as Map<String, dynamic>)['pending_approval'] =
          (fixture('snapshot_approval')['active_session'] as Map<String, dynamic>)['pending_approval'];
      final rig = Rig();
      await pumpApp(t, rig);
      await rig.connect(t, fixture('snapshot_idle'));
      await t.enterText(composerField(), draft);
      await rig.emit(t, asking);
      expect(find.text('Deny'), findsOneWidget);
      expect(t.testTextInput.isVisible, draft.isNotEmpty);
      if (draft.isEmpty) {
        await t.showKeyboard(composerField()); // asked for again: it stays
        await rig.emit(t, asking);
        expect(t.testTextInput.isVisible, isTrue);
      }
      await rig.shutdown(t);
    }
  });

  testWidgets('a long draft at large text keeps Send above the keyboard', (t) async {
    final rig = Rig();
    await pumpApp(t, rig, size: const Size(360, 640), textScale: 1.8);
    t.view.viewInsets = FakeViewPadding(bottom: 300 * t.view.devicePixelRatio);
    addTearDown(t.view.resetViewInsets);
    await rig.connect(t, fixture('snapshot_idle'));
    await t.enterText(composerField(), 'a long message that wraps ' * 12);
    await t.pump();
    expectNoException(t);
    expect(t.getRect(find.byIcon(Icons.arrow_upward_rounded)).bottom, lessThan(340));
    await t.tap(find.byIcon(Icons.arrow_upward_rounded));
    await settle(t);
    expect(rig.fake.sentOf('send_prompt'), hasLength(1));
    await rig.shutdown(t);
  });

  testWidgets('offline: send is disabled and explained, draft stays editable', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_idle'));
    await rig.status(t, 'disconnected', kind: 'network', error: 'gone');
    expect(find.textContaining('You can write now'), findsOneWidget);
    await t.enterText(composerField(), 'later');
    await t.pump();
    await t.tap(find.byIcon(Icons.arrow_upward_rounded));
    await t.pump();
    expect(rig.fake.sentOf('send_prompt'), isEmpty);
    expect(find.textContaining('Reconnecting'), findsWidgets); // banner
    await rig.shutdown(t);
  });

  testWidgets('offline: the header says Offline + last update instead of a live status', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await rig.status(t, 'disconnected', kind: 'network', error: 'gone');
    expect(find.textContaining('Last update'), findsOneWidget);
    expect(find.textContaining('Waiting for workers'), findsNothing);
    // the banner keeps its instruction in full (not truncated to a few lines)
    expect(find.textContaining('Could not reach Studio PC'), findsWidgets);
    await rig.shutdown(t);
  });

  testWidgets('offline: run timers stop ticking', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    await rig.status(t, 'disconnected', kind: 'network', error: 'gone');
    String clockTexts() => [
          for (final w in t.widgetList<Text>(find.byType(Text)))
            if (RegExp(r'\d+:\d\d').hasMatch(w.data ?? w.textSpan?.toPlainText() ?? '')) w.data ?? w.textSpan!.toPlainText(),
        ].join('|');
    final before = clockTexts();
    await t.pump(const Duration(seconds: 3));
    expect(clockTexts(), before);
    await rig.shutdown(t);
  });

  testWidgets('attachments over 23 MB are refused with a clear message', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_idle'));
    final state = t.state<ComposerState>(find.byType(Composer));
    state.addAttachmentForTest('a.bin', 16 * 1024 * 1024);
    await t.pump();
    state.addAttachmentForTest('b.bin', 8 * 1024 * 1024);
    await t.pump();
    expect(find.textContaining('limit is 23.0 MB in total'), findsOneWidget);
    expect(state.attachments.length, 1);
    expect(find.textContaining('a.bin'), findsOneWidget);
    expect(find.textContaining('16.0 MB of 23.0 MB'), findsOneWidget);
    await rig.shutdown(t);
  });
}
