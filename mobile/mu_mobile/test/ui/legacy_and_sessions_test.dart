import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/ui/format.dart';
import 'package:mu_mobile/ui/material.dart';
import 'package:mu_mobile/ui/screens/home_screen.dart';
import 'package:mu_mobile/ui/screens/session_screen.dart';
import 'package:mu_mobile/ui/widgets/common.dart';
import 'package:mu_mobile/protocol/protocol.dart';

import '../support/samples.dart' as samples;
import 'support/harness.dart';

void main() {
  testWidgets('legacy snapshot (no proto) renders and hides every new UI element', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, samples.legacySnapshot(running: false));
    await settle(t);
    expect(find.text('First'), findsOneWidget);
    expect(find.textContaining('oops', findRichText: true), findsOneWidget); // error note
    expect(find.textContaining('Plan mode'), findsNothing);
    expect(find.textContaining('Context'), findsNothing);
    expect(find.textContaining('queued'), findsNothing);
    expect(find.textContaining("Workers ·"), findsNothing);
    expect(find.text('Load earlier messages'), findsNothing);
    expect(find.textContaining('model 0'), findsNothing);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('malformed snapshot does not throw', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, {
      'proto': 'two',
      'caps': 5,
      'active_session_id': 7,
      'running': 'yes',
      'sessions': 'nope',
      'active_session': {
        'id': 3,
        'entries': [1, null, {'kind': 'turn', 'tools': 'x', 'body': 9}, {'kind': 'prompt', 'text': null}],
        'checklist': {'a': 1},
        'pending_approval': {'id': 5},
        'pending_question': {'items': 'z'},
        'active_workers': [[], 3],
        'delegated': 'x',
      },
      'quotas': [],
    });
    expectNoException(t);
    expect(find.byType(Scaffold), findsWidgets);
    await rig.emit(t, {'active_session': 12});
    expectNoException(t);
    await rig.shutdown(t);
  });

  test('visibleSessions: pinned first, archived hidden, search filters', () {
    const a = SessionSummary(id: 'a', title: 'Alpha', project: 'mu');
    const b = SessionSummary(id: 'b', title: 'Beta', pinned: true);
    const c = SessionSummary(id: 'c', title: 'Gamma', archived: true, branch: 'feature');
    expect(visibleSessions([a, b, c]).map((s) => s.id), ['b', 'a']);
    expect(visibleSessions([a, b, c], showArchived: true).map((s) => s.id), ['b', 'a', 'c']);
    expect(visibleSessions([a, b, c], query: 'MU').map((s) => s.id), ['a']);
    expect(visibleSessions([a, b, c], query: 'feat', showArchived: true).map((s) => s.id), ['c']);
    expect(visibleSessions([a, b, c], query: 'zzz'), isEmpty);
  });

  testWidgets('home: running and recent, archived folded, search, and opening does not move the desktop', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'), open: false);
    expect(find.text('Sessions'), findsOneWidget);
    expect(find.text('Running'), findsOneWidget);
    // Waiting for an approval: above the running one.
    expect(t.getTopLeft(find.text('Release checklist')).dy, lessThan(t.getTopLeft(find.text('Refactor settings page')).dy));
    expect(find.text('Old experiment'), findsNothing);
    await t.ensureVisible(find.text('ARCHIVED (1)'));
    await t.tap(find.text('ARCHIVED (1)'));
    await t.pump();
    expect(find.text('Old experiment'), findsOneWidget);

    await t.tap(find.byIcon(Icons.search_rounded));
    await t.pump();
    await t.enterText(find.byType(TextField), 'release');
    await t.pump();
    expect(find.text('Release checklist'), findsOneWidget);
    expect(find.text('Refactor settings page'), findsNothing);
    await t.tap(find.text('Release checklist'));
    await settle(t);
    expect(rig.fake.sentOf('view_session').single.params['session_id'], 'sess-pinned');
    expect(rig.fake.sentOf('select_session'), isEmpty);
    expectNoException(t);
    await rig.shutdown(t);
  });

  testWidgets('home: every day heading appears once, whatever order the desktop sends', (t) async {
    muNow = () => DateTime(2026, 6, 10, 12);
    addTearDown(() => muNow = DateTime.now);
    final snap = cloneMap(fixture('snapshot_running'));
    final base = (snap['sessions'] as List).first as Map<String, dynamic>;
    snap['needs_you'] = <dynamic>[];
    snap['sessions'] = [
      for (final (i, day) in [10, 9, 10, 1].indexed)
        {...base, 'id': 'd$i', 'title': 'Day $i', 'status': 'idle', 'running': false, 'needs_input': false, 'pinned': false, 'archived': false, 'updated_at': DateTime(2026, 6, day, 9).toUtc().toIso8601String()},
    ];
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, snap, open: false);
    for (final h in ['TODAY', 'YESTERDAY', 'EARLIER']) {
      expect(find.text(h), findsOneWidget);
    }
    expect(find.text('PINNED'), findsNothing);
    expect(t.getTopLeft(find.text('Day 2')).dy, lessThan(t.getTopLeft(find.text('YESTERDAY')).dy));
    await rig.shutdown(t);
  });

  testWidgets('home: hold a session for pin, archive and rename', (t) async {
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'), open: false);
    Future<void> act(String label) async {
      await t.longPress(find.text('Refactor settings page'));
      await settle(t);
      await t.tap(find.text(label));
      await settle(t);
    }

    await act('Pin to top');
    expect(rig.fake.sentOf('pin_session').single.params, {'session_id': 'sess-running', 'pinned': true});
    await act('Archive');
    expect(rig.fake.sentOf('archive_session').single.params['archived'], true);
    await act('Rename');
    await t.enterText(find.byType(TextField).last, 'New name');
    await t.tap(find.widgetWithText(MuButton, 'Rename'));
    await settle(t);
    expect(rig.fake.sentOf('rename_session').single.params['title'], 'New name');
    await rig.shutdown(t);
  });

  testWidgets('home: an approval of any session is answered in place, for that session only', (t) async {
    final snap = cloneMap(fixture('snapshot_approval'));
    final pending = cloneMap((snap['active_session'] as Map<String, dynamic>)['pending_approval'] as Map<String, dynamic>);
    (snap['active_session'] as Map<String, dynamic>)['pending_approval'] = null;
    snap['needs_you'] = [
      {'session_id': 'sess-pinned', 'title': 'Release checklist', 'approval': {...pending, 'id': 'req-other', 'title': 'Publish'}, 'question': null},
    ];
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, snap, open: false);
    expect(find.text('Publish'), findsOneWidget);
    await t.tap(find.text('Deny'), warnIfMissed: false); // too early: a fresh card is locked
    await t.pump();
    expect(rig.fake.sentOf('approve'), isEmpty);
    await t.pump(const Duration(milliseconds: 800));

    // The list changes under the finger: every card locks again.
    final moved = cloneMap(snap);
    (moved['needs_you'] as List).insert(0, {'session_id': 'sess-approval', 'title': 'Other', 'approval': pending, 'question': null});
    await rig.emit(t, moved);
    await t.ensureVisible(find.text('Deny').last);
    await t.pump(const Duration(milliseconds: 50));
    await t.tap(find.text('Deny').last, warnIfMissed: false);
    await t.pump();
    expect(rig.fake.sentOf('approve'), isEmpty);

    await t.pump(const Duration(milliseconds: 800));
    await t.tap(find.text('Deny').last);
    await settle(t);
    final p = rig.fake.sentOf('approve').single.params;
    expect((p['request_id'], p['session_id'], p['target'], p['approved']), ('req-other', 'sess-pinned', true, false));
    await rig.shutdown(t);
  });

  testWidgets('home: a command that was cut offers no approval, only its session', (t) async {
    final snap = cloneMap(fixture('snapshot_approval'));
    final pending = cloneMap((snap['active_session'] as Map<String, dynamic>)['pending_approval'] as Map<String, dynamic>);
    (snap['active_session'] as Map<String, dynamic>)['pending_approval'] = null;
    snap['needs_you'] = [
      {'session_id': 'sess-pinned', 'title': 'Release checklist', 'approval': {...pending, 'command_truncated': true}, 'question': null},
    ];
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, snap, open: false);
    await t.pump(const Duration(seconds: 1));
    expect(find.text('Approve anyway'), findsNothing);
    expect(find.text('Approve'), findsNothing);
    expect(find.text('Open to approve'), findsOneWidget);
    await rig.shutdown(t);
  });

  testWidgets('home: New session asks for a folder and opens the session it started', (t) async {
    final rig = Rig();
    rig.fake.responder = (a, p) => switch (a) {
          'folders' => const Reply(ok: true, data: {
              'ok': true,
              'folders': [
                {'path': 'C:/work/mu', 'name': 'mu', 'branch': 'main'},
              ],
            }),
          'new_session' => const Reply(ok: true, data: {'ok': true, 'session_id': 'sess-new'}),
          _ => null,
        };
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'), open: false);
    await t.tap(find.text('New session'));
    await settle(t);
    expect(find.text('New session in'), findsOneWidget);
    await t.tap(find.byIcon(Icons.folder_outlined).first);
    await settle(t);
    final p = rig.fake.sentOf('new_session').single.params;
    expect(p['background'], true);
    expect(p['folder'], isNotEmpty);
    expect(t.widget<SessionScreen>(find.byType(SessionScreen)).sessionId, 'sess-new');
    await rig.shutdown(t);
  });
}
