import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';
import 'package:mu_mobile/state/session_store.dart';
import 'package:mu_mobile/transport/fake_transport.dart';
import 'package:mu_mobile/transport/scheduler.dart';
import 'package:mu_mobile/transport/transport.dart';

import 'support/samples.dart';

void main() {
  late FakeTransport tr;
  late FakeScheduler sched;
  late SessionStore store;

  Future<void> settle() => Future<void>.delayed(Duration.zero);

  setUp(() {
    tr = FakeTransport();
    sched = FakeScheduler(DateTime.fromMillisecondsSinceEpoch(5000000));
    store = SessionStore(transport: tr, scheduler: sched);
  });

  tearDown(() {
    store.dispose();
    tr.dispose();
  });

  Future<void> feed(Map<String, dynamic> snap) async {
    tr.emitSnapshot(snap);
    await settle();
  }

  test('snapshot fills the fine-grained listenables', () async {
    await feed(proto2Snapshot());
    expect(store.activeId.value, 's1');
    expect(store.header.value.title, 'First');
    expect(store.header.value.queued, 2);
    expect(store.entries.value.length, 3);
    expect(store.approval.value!.id, 'ap1');
    expect(store.question.value, isNotNull);
    expect(store.workers.value.single.id, 'w1');
    expect(store.delegated.value.single.id, 's1-t1~dw1-0');
    expect(store.lead.value!.wait, 'tool');
    expect(store.context.value!.cap, 200000);
    expect(store.activity.value!.tracks.length, 1);
    expect(store.diff.value!.files, 2);
    expect(store.quotas.value.claude!.plan, 'Max');
    expect(store.attention.value!.seq, 1);
    expect(store.caps.value.proto, 2);
    expect(store.sessions.value.single.pinned, isTrue);
  });

  test('a streaming token only notifies entries, not header/approval/workers', () async {
    final m = proto2Snapshot();
    await feed(m);
    var header = 0, entries = 0, approval = 0, workers = 0, quotas = 0, sessions = 0;
    store.header.addListener(() => header++);
    store.entries.addListener(() => entries++);
    store.approval.addListener(() => approval++);
    store.workers.addListener(() => workers++);
    store.quotas.addListener(() => quotas++);
    store.sessions.addListener(() => sessions++);
    final m2 = clone(m);
    m2['server_now_ms'] = 1000350;
    (((m2['active_session'] as Map)['entries'] as List)[1] as Map)['body'] = 'hi there, streaming';
    await feed(m2);
    expect(entries, 1);
    expect(header, 0);
    expect(approval, 0);
    expect(workers, 0);
    expect(quotas, 0);
    expect(sessions, 0);
    // an identical snapshot notifies nothing at all
    await feed(clone(m2));
    expect(entries, 1);
  });

  test('clock anchor advances locally between snapshots', () async {
    await feed(proto2Snapshot()); // server_now_ms = 1_000_000
    expect(store.serverNowMs(), 1000000);
    sched.advance(const Duration(milliseconds: 1500));
    expect(store.serverNowMs(), 1001500);
    expect(store.msSince(1000000), 1500);
    expect(store.msSince(2000000), 0);
    expect(store.msSince(0), 0);
  });

  test('legacy desktop: new commands are unsupported without sending', () async {
    await feed(legacySnapshot());
    expect(store.supports('send_prompt'), isTrue);
    expect(store.supports('compact'), isFalse);
    final r = await store.compact();
    expect(r.error, 'unsupported');
    expect(tr.sent, isEmpty);
    expect(store.hasOlder.value, isFalse);
  });

  test('unknown-action reply is remembered per command until the next welcome', () async {
    await feed(proto2Snapshot());
    tr.responder = (a, p) =>
        a == 'compact' ? Reply.fromData({'ok': false, 'error': 'Unknown remote action: compact'}) : null;
    final r1 = await store.compact();
    expect(r1.isUnknownAction, isTrue);
    expect(store.unsupported.value, {'compact'});
    expect(store.supports('compact'), isFalse);
    final r2 = await store.compact();
    expect(r2.error, 'unsupported');
    expect(tr.sentOf('compact').length, 1);
    expect(store.supports('pin_session'), isTrue);
    tr.emit(const WelcomeEvent(host: 'h'));
    await settle();
    expect(store.supports('compact'), isTrue);
  });

  test('commands attach session_id and request_id', () async {
    await feed(proto2Snapshot());
    await store.sendPrompt('go', steer: true);
    await store.stop();
    await store.approve(true);
    await store.setPlanMode(true);
    expect(tr.sentOf('send_prompt').single.params, {'session_id': 's1', 'text': 'go', 'steer': true});
    expect(tr.sentOf('stop').single.params, {'session_id': 's1'});
    expect(tr.sentOf('approve').single.params, {'session_id': 's1', 'request_id': 'ap1', 'approved': true, 'command_bytes': 12});
    expect(tr.sentOf('set_plan_mode').single.params['on'], true);
  });

  test('approve without a pending approval does not send', () async {
    await feed(legacySnapshot());
    final r = await store.approve(true);
    expect(r.error, 'no_pending_approval');
    expect(tr.sent, isEmpty);
  });

  test('bypass confirm round trip', () async {
    await feed(proto2Snapshot());
    tr.responder = (a, p) => a == 'approve' && p['bypass_confirmed'] != true
        ? Reply.fromData({'ok': false, 'error': 'bypass_needs_confirm'})
        : null;
    final first = await store.approve(true, bypass: true);
    expect(first.needsBypassConfirm, isTrue);
    final second = await store.approve(true, bypass: true, bypassConfirmed: true);
    expect(second.ok, isTrue);
    expect(tr.sentOf('approve').last.params['bypass_confirmed'], true);
  });

  test('send before the first snapshot omits an empty session_id', () async {
    await store.stop();
    expect(tr.sent.single.params.containsKey('session_id'), isFalse);
  });

  test('a reply carrying state is applied (select_session)', () async {
    await feed(legacySnapshot());
    final other = legacySnapshot();
    other['active_session_id'] = 's2';
    (other['active_session'] as Map<String, dynamic>)['id'] = 's2';
    (other['active_session'] as Map<String, dynamic>)['title'] = 'Second';
    tr.responder = (a, p) => Reply.fromData({'ok': true, 'state': other});
    final r = await store.openSession('s2');
    expect(r.ok, isTrue);
    expect(store.activeId.value, 's2');
    expect(store.header.value.title, 'Second');
  });

  test('the command future carries the error so the UI can keep the composer text', () async {
    await feed(proto2Snapshot());
    tr.responder = (a, p) => Reply.fromData({'ok': false, 'error': 'session_mismatch'});
    final r = await store.sendPrompt('keep me');
    expect(r.ok, isFalse);
    expect(r.isSessionMismatch, isTrue);
  });

  test('older entries paging via entries_before', () async {
    final m = proto2Snapshot();
    (m['active_session'] as Map<String, dynamic>)['truncated_older'] = true;
    await feed(m);
    expect(store.hasOlder.value, isTrue);
    tr.responder = (a, p) {
      if (a != 'entries_before') return null;
      expect(p['id'], 'p1'); // first entry with an id
      return Reply.fromData({
        'ok': true,
        'has_more': false,
        'entries': [
          {'kind': 'prompt', 'id': 'old1', 'text': 'older', 'time': '09:00'},
          {'kind': 'note', 'text': 'older note', 'is_error': false},
        ],
      });
    };
    final r = await store.loadOlder();
    expect(r!.ok, isTrue);
    expect(store.entries.value.length, 5);
    expect(store.entries.value.first.id, 'old1');
    expect(store.hasOlder.value, isFalse);
    // live updates keep the older page in front, without duplicating
    final m2 = clone(m);
    (((m2['active_session'] as Map)['entries'] as List)[1] as Map)['body'] = 'changed';
    await feed(m2);
    expect(store.entries.value.length, 5);
    expect(store.entries.value.first.id, 'old1');
    // switching session drops the older pages
    final m3 = clone(m);
    m3['active_session_id'] = 's9';
    (m3['active_session'] as Map)['id'] = 's9';
    await feed(m3);
    expect(store.entries.value.length, 3);
  });

  test('older pages with a lead that reuses one turn id: nothing lost, nothing doubled', () async {
    Map<String, dynamic> prompt(int i) => {'kind': 'prompt', 'id': 'p$i', 'text': 'q$i', 'time': '10:00'};
    Map<String, dynamic> turn(int i) => {'kind': 'turn', 'id': 'lead', 'role': 'Lead', 'body': 'a$i'};
    final all = [for (var i = 0; i < 6; i++) ...[prompt(i), turn(i)]];
    Map<String, dynamic> window(List<Map<String, dynamic>> entries) {
      final m = proto2Snapshot();
      (m['active_session'] as Map<String, dynamic>)
        ..['truncated_older'] = true
        ..['entries'] = entries;
      return m;
    }

    List<String> shown() =>
        [for (final e in store.entries.value) e is PromptEntry ? e.text : (e as TurnEntry).body];

    await feed(window(all.sublist(7, 10))); // a3 q4 a4
    tr.responder = (a, p) {
      if (a != 'entries_before') return null;
      expect(p['id'], 'p4'); // a prompt, never the ambiguous turn id
      return Reply.fromData({'ok': true, 'has_more': true, 'entries': all.sublist(4, 8)});
    };
    await store.loadOlder();
    expect(shown(), ['q2', 'a2', 'q3', 'a3', 'q4', 'a4']);
    // The live window moves on: what slides out of it stays.
    await feed(window(all.sublist(8, 12)));
    expect(shown(), ['q2', 'a2', 'q3', 'a3', 'q4', 'a4', 'q5', 'a5']);
  });

  test('models catalog is fetched once and cached', () async {
    await feed(proto2Snapshot());
    tr.responder = (a, p) => a == 'models'
        ? Reply.fromData({
            'ok': true,
            'models': [
              {'id': 'm1', 'name': 'Model 1', 'provider': 'claude'},
              {'name': 'no id'},
            ],
            'efforts': ['low', 'high'],
          })
        : null;
    final c1 = await store.loadModels();
    final c2 = await store.loadModels();
    expect(c1!.models.single.id, 'm1');
    expect(c1.efforts, ['low', 'high']);
    expect(identical(c1, c2), isTrue);
    expect(tr.sentOf('models').length, 1);
  });

  test('reset returns to the empty state', () async {
    await feed(proto2Snapshot());
    store.reset();
    expect(store.activeId.value, '');
    expect(store.entries.value, isEmpty);
    expect(store.approval.value, isNull);
    expect(store.caps.value.isLegacy, isTrue);
  });
}
