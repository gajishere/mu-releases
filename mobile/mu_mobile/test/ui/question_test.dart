import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';
import 'package:mu_mobile/ui/material.dart';
import 'package:mu_mobile/ui/widgets/chat_extras.dart';
import 'package:mu_mobile/ui/widgets/question_card.dart';

import 'support/harness.dart';

Question q(List<(String, List<String>, bool)> items, {int idx = 0}) => Question(
      activeIdx: idx,
      items: [for (final i in items) QuestionItem(question: i.$1, options: i.$2, multiSelect: i.$3)],
    );

void main() {
  testWidgets('walks both questions and sends the answers', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_question'));
    expect(find.text('Question 1 of 2'), findsOneWidget);
    expect(find.text('Which database?'), findsOneWidget);
    await t.tap(find.text('Postgres'));
    await t.pump();
    await t.tap(find.text('Next'));
    await t.pump();
    expect(find.text('Question 2 of 2'), findsOneWidget);
    await t.ensureVisible(find.text('Migrations'));
    await t.pump();
    await t.tap(find.text('Migrations'));
    await t.pump();
    await t.ensureVisible(find.text('Backups'));
    await t.pump();
    await t.tap(find.text('Backups'));
    await t.pump();
    await t.ensureVisible(find.text('Send answers'));
    await t.pump();
    await t.runAsync(() async {
      await t.tap(find.text('Send answers'));
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await t.pump();
    final answers = rig.fake.sentOf('answer_question').single.params['answers'] as List;
    expect(answers[0], {'question': 'Which database?', 'selected': ['Postgres']});
    expect(answers[1], {'question': 'Which extras should I add?', 'selected': ['Migrations', 'Backups']});
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('state resets when the question changes and follows active_idx; out-of-range idx is safe', (t) async {
    final rig = Rig();
    final key = GlobalKey();
    Widget host(Question question) => Builder(builder: (_) => QuestionCardBody(key: key, question: question, sessionId: 's'));
    await pumpWidgetUnderCore(t, rig, host(q([('A?', ['a1', 'a2'], false), ('B?', ['b1'], false)])));
    await t.tap(find.text('a2'));
    await t.pump();
    expect(find.text('Next'), findsOneWidget);
    // Same questions, desktop moved to the second one: the card follows.
    await pumpWidgetUnderCore(t, rig, host(q([('A?', ['a1', 'a2'], false), ('B?', ['b1'], false)], idx: 1)));
    expect(find.text('Question 2 of 2'), findsOneWidget);
    // Different questions: everything starts over.
    await pumpWidgetUnderCore(t, rig, host(q([('C?', ['c1'], true), ('D?', ['d1'], false)])));
    expect(find.text('Question 1 of 2'), findsOneWidget);
    expect(find.text('C?'), findsOneWidget);
    // Nothing selected: Next is disabled (no answer yet).
    await t.tap(find.text('Next'));
    await t.pump();
    expect(find.text('Question 1 of 2'), findsOneWidget);
    // Out-of-range active_idx must not throw.
    await pumpWidgetUnderCore(t, rig, host(q([('E?', ['e1'], false)], idx: 99)));
    expect(find.text('Question'), findsOneWidget);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('a question without options still renders', (t) async {
    final rig = Rig();
    await pumpWidgetUnderCore(t, rig, QuestionCardBody(question: q([('Free text?', const [], false)]), sessionId: 's'));
    expect(find.text('Free text?'), findsOneWidget);
    await t.enterText(find.byType(TextField), 'my own');
    await t.pump();
    expect(find.text('Send answers'), findsOneWidget);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('each look is shown above its own button', (t) async {
    final rig = Rig();
    final question = Question.parse({
      'id': 's-1',
      'items': [
        {
          'question': 'Which look?',
          'options': ['Calm', 'Loud', 'None'],
          'pictures': ['C:/x/a.png', 'C:/x/b.png', ''],
        },
      ],
    })!;
    await pumpWidgetUnderCore(t, rig, QuestionCardBody(question: question, sessionId: 's'));
    final pictures = t.widgetList<MuPicture>(find.byType(MuPicture)).map((p) => p.src).toList();
    expect(pictures, ['C:/x/a.png', 'C:/x/b.png']);
    expect(find.text('None'), findsOneWidget);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('a key is hidden while it is typed', (t) async {
    final rig = Rig();
    final question = Question.parse({
      'id': 's-1',
      'items': [
        {'question': 'The agent needs STRIPE_KEY.', 'secret': true},
      ],
    })!;
    await pumpWidgetUnderCore(t, rig, QuestionCardBody(question: question, sessionId: 's'));
    final field = t.widget<TextField>(find.byType(TextField));
    expect(field.obscureText, isTrue);
    expect(field.enableSuggestions, isFalse);
    await rig.shutdown(t);
  });
}
