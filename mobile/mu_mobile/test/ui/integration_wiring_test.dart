import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';
import 'package:mu_mobile/ui/errors.dart';
import 'package:mu_mobile/ui/material.dart';
import 'package:mu_mobile/ui/screens/session_screen.dart';
import 'package:mu_mobile/ui/widgets/composer.dart';
import 'package:mu_mobile/ui/widgets/connection_banner.dart';

import 'support/harness.dart';

Finder composerField() => find.descendant(of: find.byType(Composer), matching: find.byType(TextField));

Future<void> tapAsync(WidgetTester t, Finder f) async {
  await t.runAsync(() async {
    await t.tap(f);
    await Future<void>.delayed(const Duration(milliseconds: 20));
  });
  await t.pump();
}

Map<String, dynamic> inSession(Map<String, dynamic> snap, String id) {
  final m = cloneMap(snap);
  m['active_session_id'] = id;
  (m['active_session'] as Map<String, dynamic>)['id'] = id;
  return m;
}

void main() {
  testWidgets('each session keeps its own draft and the prompt carries the session it was written in', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    final idle = oldDesktop(fixture('snapshot_idle')); // the phone follows an older desktop's active session
    await rig.connect(t, idle);
    await t.enterText(composerField(), 'draft for idle');
    await t.pump();

    await rig.emit(t, inSession(idle, 'sess-pinned'));
    expect(t.widget<TextField>(composerField()).controller!.text, '', reason: 'a draft never follows a session switch');
    await t.enterText(composerField(), 'draft for pinned');
    await t.pump();

    await rig.emit(t, idle);
    expect(t.widget<TextField>(composerField()).controller!.text, 'draft for idle');

    await tapAsync(t, find.byIcon(Icons.arrow_upward_rounded));
    final sent = rig.fake.sentOf('send_prompt').single.params;
    expect(sent['session_id'], 'sess-idle');
    expect(sent['text'], 'draft for idle');
    expect(rig.core.store.draftFor('sess-idle'), '');
    expect(rig.core.store.draftFor('sess-pinned'), 'draft for pinned');
    await rig.shutdown(t);
  });

  testWidgets('session_mismatch says the desktop switched sessions, keeps the draft and refreshes', (t) async {
    final rig = Rig();
    rig.fake.responder = (a, p) => a == 'send_prompt' ? Reply.failure('session_mismatch') : null;
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_idle'));
    await t.enterText(composerField(), 'hello');
    await t.pump();
    await tapAsync(t, find.byIcon(Icons.arrow_upward_rounded));
    expect(find.textContaining('The desktop switched sessions. Check and try again.'), findsOneWidget);
    expect(find.textContaining('Your draft is kept'), findsOneWidget);
    expect(find.textContaining('This may have been sent'), findsNothing);
    expect(t.widget<TextField>(composerField()).controller!.text, 'hello');
    expect(rig.fake.sentOf('state'), isNotEmpty);
    await rig.shutdown(t);
  });

  testWidgets('a lost answer (Reply.uncertain) says the prompt may have been sent; other failures say not sent', (t) async {
    final rig = Rig();
    rig.fake.responder = (a, p) => a == 'send_prompt' ? Reply.failure('disconnected') : null;
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_idle'));
    await t.enterText(composerField(), 'x');
    await t.pump();
    await tapAsync(t, find.byIcon(Icons.arrow_upward_rounded));
    expect(find.textContaining('This may have been sent. Check the chat before sending again.'), findsOneWidget);
    expect(find.textContaining('Not sent.'), findsNothing);

    rig.fake.responder = (a, p) => a == 'send_prompt' ? Reply.failure('busy') : null;
    await tapAsync(t, find.byIcon(Icons.arrow_upward_rounded));
    expect(find.textContaining('Not sent.'), findsOneWidget);
    expect(find.textContaining('This may have been sent'), findsNothing);
    await rig.shutdown(t);
  });

  for (final old in [false, true]) {
    testWidgets('a notification tap opens its session above whatever was open (${old ? 'older' : 'current'} desktop)', (t) async {
      final rig = Rig();
      final snap = old ? oldDesktop(fixture('snapshot_idle')) : fixture('snapshot_idle');
      rig.fake.responder = (a, p) => a == 'view_session' || a == 'select_session'
          ? Reply.fromData({'ok': true, 'state': inSession(snap, 'sess-pinned')})
          : null;
      await pumpApp(t, rig);
      await rig.connect(t, snap);
      expect(find.byType(SessionScreen), findsOneWidget);
      rig.core.openSession('sess-pinned');
      await settle(t);
      expect(t.widget<SessionScreen>(find.byType(SessionScreen)).sessionId, 'sess-pinned');
      expect(find.byType(Composer), findsOneWidget);
      expect(rig.fake.sentOf(old ? 'select_session' : 'view_session').last.params['session_id'], 'sess-pinned');
      expect(rig.fake.sentOf(old ? 'view_session' : 'select_session'), isEmpty);
      await t.binding.handlePopRoute(); // back lands on the sessions, not on the first session
      await settle(t);
      expect(find.byType(SessionScreen), findsNothing);
      await rig.shutdown(t);
    });
  }

  testWidgets('the next waiting approval appears as a fresh card with its own 700 ms lock', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    final first = fixture('snapshot_approval');
    await rig.connect(t, first);
    await t.pump(const Duration(milliseconds: 800));
    await tapAsync(t, find.text('Deny'));
    expect(rig.fake.sentOf('approve').length, 1);
    expect(rig.fake.sentOf('approve').single.params['session_id'], 'sess-approval');

    final next = cloneMap(first);
    final a = (next['active_session'] as Map<String, dynamic>)['pending_approval'] as Map<String, dynamic>;
    a['id'] = 'req-next';
    a['title'] = 'Next command';
    await rig.emit(t, next);
    await t.pump(const Duration(milliseconds: 100));
    expect(find.text('Next command'), findsOneWidget);
    await tapAsync(t, find.text('Deny')); // still locked
    expect(rig.fake.sentOf('approve').length, 1);
    await t.pump(const Duration(milliseconds: 800));
    await tapAsync(t, find.text('Deny'));
    expect(rig.fake.sentOf('approve').length, 2);
    expect(rig.fake.sentOf('approve').last.params['request_id'], 'req-next');
    await rig.shutdown(t);
  });

  testWidgets('"Approve and stop asking" confirmation says only this request is approved', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_approval'));
    await t.pump(const Duration(milliseconds: 800));
    await t.ensureVisible(find.byIcon(Icons.more_horiz_rounded));
    await t.pump();
    await t.tap(find.byIcon(Icons.more_horiz_rounded));
    await settle(t);
    await t.tap(find.text('Approve and stop asking…'));
    await settle(t);
    expect(find.textContaining('Only this request is approved now'), findsOneWidget);
    expect(find.textContaining('Requests already waiting still need your decision'), findsOneWidget);
    expect(find.textContaining('New requests will run without asking'), findsOneWidget);
    await rig.shutdown(t);
  });

  group('error copy', () {
    test('new codes have human text', () {
      expect(humanErrorCode('abi_mismatch'), "This app build doesn't match its native library. Reinstall the app.");
      expect(humanErrorCode('snapshot_too_large'),
          'The desktop sent more than the phone can show. Update Mu on the desktop.');
      for (final c in ['arg_too_long', 'overflow', 'bypass_needs_confirm', 'approval_too_fresh', 'run_active', 'not_connected']) {
        expect(humanErrorCode(c), isNot(c), reason: c);
        expect(humanErrorCode(c), endsWith('.'), reason: c);
      }
    });

    test('connection banner copy follows the machine code', () {
      expect(connectionErrorText('internal', 'raw', 'Studio', code: 'abi_mismatch'), contains('Reinstall the app'));
      expect(connectionErrorText('protocol', 'raw', 'Studio', code: 'snapshot_too_large'), contains('Update Mu on the desktop'));
      expect(connectionErrorText('protocol', 'raw', 'Studio', code: 'bad_ticket'), contains('Scan the QR code'));
      expect(connectionErrorText('network', null, 'Studio'), contains('Could not reach Studio'));
    });

    test('reply overflow and events with truncated: true are tolerated', () {
      final r = Reply.fromData({'ok': false, 'error': 'overflow', 'kind': 'internal'});
      expect(r.ok, isFalse);
      expect(r.error, 'overflow');
      expect(MuSnapshot.parse({'type': 'welcome', 'host': 'x', 'truncated': true}).caps.isLegacy, isTrue);
    });
  });
}
