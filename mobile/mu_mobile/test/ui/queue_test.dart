import 'package:mu_mobile/ui/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';

import 'support/harness.dart';

void main() {
  testWidgets('an edit that comes too late keeps the text and says why', (t) async {
    final rig = Rig();
    var fail = true;
    rig.fake.responder = (a, p) {
      if (a != 'queue_edit') return null;
      expect(p['text'], 'new words');
      return fail ? Reply.failure('queue_item_not_found') : Reply.fromData({'ok': true});
    };
    await pumpApp(t, rig);
    final snap = cloneMap(fixture('snapshot_running'));
    (snap['active_session'] as Map<String, dynamic>)['held'] = [
      {'id': 'q1', 'text': 'old words', 'attachments': 0, 'truncated': false},
    ];
    await rig.connect(t, snap);
    await t.tap(find.textContaining('1 message waiting'));
    await settle(t);
    await t.tap(find.byIcon(Icons.edit_outlined));
    await settle(t);
    final box = find.descendant(of: find.byType(AlertDialog), matching: find.byType(TextField));
    await t.enterText(box, 'new words');

    Future<void> save() async {
      await t.runAsync(() async {
        await t.tap(find.text('Save'));
        await Future<void>.delayed(const Duration(milliseconds: 20));
      });
      await settle(t);
    }

    await save();
    expect(find.textContaining('already sent or removed'), findsOneWidget);
    expect(find.text('new words'), findsOneWidget);
    fail = false;
    await save();
    expect(find.byType(AlertDialog), findsNothing);
    expectNoException(t);
    await rig.shutdown(t);
  });
}
