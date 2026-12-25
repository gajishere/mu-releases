import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';
import 'package:mu_mobile/ui/widgets/transcript.dart';

import 'support/harness.dart';

PromptEntry _p(String id) => PromptEntry(id: id, text: id, time: '10:00');
TurnEntry _t(String body) => TurnEntry(id: 'lead', role: 'Lead', body: body);
DelegatedTurn _d(int i, {String prompt = '', String parent = 'lead', bool live = false}) =>
    DelegatedTurn(id: '$parent~dw1-$i', parentId: parent, promptId: prompt, idx: i, streaming: live);

void main() {
  List<String> keys(List<MuEntry> e) => [for (final i in buildTranscriptItems(e, const [])) i.key];

  test('rows keep unique, stable keys although a lead reuses one turn id', () {
    final list = [_p('a'), _t('1'), const NoteEntry(text: 'n'), _p('b'), _t('2')];
    final k = keys(list);
    expect(k.toSet().length, k.length);
    expect(keys([...list, _p('c'), _t('3')]).take(5), k, reason: 'appending');
    expect(keys([_p('0'), _t('0'), ...list]).skip(2), k, reason: 'older page in front');
    expect(keys([_p('a'), _p('a')]).toSet().length, 2, reason: 'a repeated prompt id is not trusted either');
  });

  test('workers go under the reply they worked for', () {
    final list = [_p('a'), _t('1'), _p('b'), _t('2')];
    List<String> order(List<DelegatedTurn> d) => [
          for (final i in buildTranscriptItems(list, d))
            i.workers == null ? (i.entry is PromptEntry ? 'p' : (i.entry! as TurnEntry).body) : 'w${i.workers!.length}'
        ];
    expect(order([_d(0, prompt: 'a')]), ['p', '1', 'w1', 'p', '2']);
    expect(order([_d(0, prompt: 'b'), _d(1, prompt: 'b')]), ['p', '1', 'p', '2', 'w2']);
    expect(order([_d(0)]), ['p', '1', 'p', '2', 'w1'], reason: 'older desktop: the newest reply');
    expect(order([_d(0, prompt: 'gone')]), ['p', '1', 'p', '2'], reason: 'its reply is not loaded');
    expect(order([_d(0, prompt: 'gone', live: true)]), ['p', '1', 'p', '2', 'w1'], reason: 'running always shows');
    // A follow-up queued during the run comes after the turn that started the workers.
    expect(buildTranscriptItems([_p('a'), _t('1'), _p('b')], [_d(0, prompt: 'b')])[2].workers, isNotNull);
  });

  testWidgets('a chat with several replies survives a new message', (t) async {
    Map<String, dynamic> snap(int turns) {
      final m = cloneMap(fixture('snapshot_idle'));
      (m['active_session'] as Map<String, dynamic>)['entries'] = [
        for (var i = 0; i < turns; i++) ...[
          {'kind': 'prompt', 'id': 'p$i', 'text': 'q$i', 'time': '10:00', 'badge': ''},
          {'kind': 'note', 'text': 'Approved: `ls $i`', 'is_error': false},
          {'kind': 'turn', 'id': 'lead', 'role': 'Lead', 'body': 'answer $i', 'streaming': i == turns - 1},
        ],
      ];
      return m;
    }

    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, snap(2));
    expect(find.textContaining('answer 1', findRichText: true), findsOneWidget);
    for (var n = 3; n < 6; n++) {
      await rig.emit(t, snap(n));
      await settle(t);
      expectNoException(t);
      expect(find.textContaining('answer ${n - 1}', findRichText: true), findsOneWidget);
    }
    expect(find.textContaining('ls 4', findRichText: true), findsOneWidget);
    expect(find.textContaining('`'), findsNothing);
  });

  testWidgets('loading earlier messages does not move what is on screen', (t) async {
    // Older answers are much taller than the shown ones, so a guess from the shown rows would miss.
    List<Map<String, dynamic>> turns(int from, int to, int lines) => [
          for (var i = from; i < to; i++) ...[
            {'kind': 'prompt', 'id': 'p$i', 'text': 'question $i', 'time': '10:00', 'badge': ''},
            {'kind': 'turn', 'id': 'lead', 'role': 'Lead', 'body': List.filled(lines, 'line').join('\n\n')},
          ],
        ];
    final m = cloneMap(fixture('snapshot_idle'));
    (m['active_session'] as Map<String, dynamic>)
      ..['entries'] = turns(20, 40, 2)
      ..['truncated_older'] = true;
    final rig = Rig();
    rig.fake.responder = (action, params) => action == 'entries_before'
        ? Reply(ok: true, data: {'entries': turns(0, 20, 30), 'has_more': false})
        : null;
    await pumpApp(t, rig);
    await rig.connect(t, m);
    final load = find.text('Load earlier messages');
    for (var i = 0; i < 60 && load.hitTestable().evaluate().isEmpty; i++) {
      await t.drag(find.byType(Transcript), const Offset(0, 300));
      await t.pump(const Duration(milliseconds: 300));
    }
    await settle(t);
    final before = t.getTopLeft(find.text('question 20')).dy;
    await t.runAsync(() async {
      await t.tap(load);
      await Future<void>.delayed(const Duration(milliseconds: 20));
    });
    await settle(t);
    expect(t.getTopLeft(find.text('question 20')).dy, closeTo(before, 60));
    await t.drag(find.byType(Transcript), const Offset(0, 300));
    await settle(t);
    expect(find.text('line'), findsWidgets);
    expectNoException(t);
    await rig.shutdown(t);
  });
}
