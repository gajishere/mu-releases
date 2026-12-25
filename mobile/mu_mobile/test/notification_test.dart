import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';
import 'package:mu_mobile/state/notification_backend.dart';
import 'package:mu_mobile/state/notification_logic.dart';
import 'package:mu_mobile/state/notification_service.dart';
import 'package:mu_mobile/state/ticket_store.dart';

import 'support/samples.dart';

MuSnapshot snap(Map<String, dynamic> m) => MuSnapshot.parse(m);

Map<String, dynamic> legacy({bool running = false, String? approvalId, bool question = false, bool stopped = false}) {
  final m = legacySnapshot(
    running: running,
    approval: approvalId == null ? null : {'id': approvalId, 'title': 'Run ls', 'command': 'ls'},
  );
  m['stopped_by_user'] = stopped;
  if (question) {
    (m['active_session'] as Map<String, dynamic>)['pending_question'] = {
      'active_idx': 0,
      'items': [
        {'question': 'Which one?', 'options': ['a'], 'multi_select': false},
      ],
    };
  }
  return m;
}

Map<String, dynamic> p2({int? seq, String kind = 'approval'}) {
  final m = legacy();
  m['proto'] = 2;
  m['caps'] = ['ctx'];
  m['server_now_ms'] = 1;
  if (seq != null) m['attention'] = {'seq': seq, 'kind': kind, 'session_id': 's1', 'title': 'T', 'text': 'body'};
  return m;
}

class FakeBackend implements NotificationBackend {
  FakeBackend({this.permission = true, this.supportedFlag = true});
  bool permission;
  bool supportedFlag;
  final shown = <NotifyEvent>[];
  int permissionRequests = 0;
  bool serviceRunning = false;
  String serviceText = '';
  String? launch;

  @override
  bool get supported => supportedFlag;
  @override
  Future<void> init(void Function(String sessionId) onTap) async {}
  @override
  Future<bool> requestPermission() async {
    permissionRequests++;
    return permission;
  }

  @override
  Future<bool> hasPermission() async => permission;
  @override
  Future<void> show(NotifyEvent e) async => shown.add(e);
  @override
  Future<String?> launchSessionId() async => launch;
  @override
  Future<bool> startService(String text) async {
    serviceRunning = true;
    serviceText = text;
    return true;
  }

  @override
  Future<void> updateService(String text) async => serviceText = text;
  @override
  Future<void> stopService() async => serviceRunning = false;
}

void main() {
  group('NotificationPolicy with attention (proto 2)', () {
    test('first snapshot only baselines', () {
      final p = NotificationPolicy();
      expect(p.evaluate(snap(p2(seq: 5)), appInForeground: false), isEmpty);
    });

    test('seq increase in background raises one event, deduped by seq', () {
      final p = NotificationPolicy();
      p.evaluate(snap(p2(seq: 1)), appInForeground: false);
      final ev = p.evaluate(snap(p2(seq: 2)), appInForeground: false);
      expect(ev.length, 1);
      expect(ev.single.channel, NotifyChannel.approvals);
      expect(ev.single.kind, 'approval');
      expect(ev.single.sessionId, 's1');
      expect(ev.single.title, 'T');
      // same seq again: nothing
      expect(p.evaluate(snap(p2(seq: 2)), appInForeground: false), isEmpty);
      // next
      expect(p.evaluate(snap(p2(seq: 3, kind: 'done')), appInForeground: false).single.channel, NotifyChannel.runFinished);
    });

    test('foreground consumes the seq without notifying', () {
      final p = NotificationPolicy();
      p.evaluate(snap(p2(seq: 1)), appInForeground: true);
      expect(p.evaluate(snap(p2(seq: 2)), appInForeground: true), isEmpty);
      // going to background does not replay seq 2
      expect(p.evaluate(snap(p2(seq: 2)), appInForeground: false), isEmpty);
      expect(p.evaluate(snap(p2(seq: 3)), appInForeground: false).length, 1);
    });

    test('lower seq (desktop restarted) re-baselines silently', () {
      final p = NotificationPolicy();
      p.evaluate(snap(p2(seq: 10)), appInForeground: false);
      expect(p.evaluate(snap(p2(seq: 1)), appInForeground: false), isEmpty);
      expect(p.evaluate(snap(p2(seq: 2)), appInForeground: false).length, 1);
    });

    test('attention kinds map to channels', () {
      NotifyEvent run(String kind) {
        final p = NotificationPolicy();
        p.evaluate(snap(p2(seq: 1)), appInForeground: false);
        return p.evaluate(snap(p2(seq: 2, kind: kind)), appInForeground: false).single;
      }

      expect(run('question').channel, NotifyChannel.approvals);
      expect(run('question').kind, 'question');
      expect(run('failed').channel, NotifyChannel.runFinished);
      expect(run('failed').kind, 'failed');
      expect(run('done').kind, 'done');
      expect(run('something_new').channel, NotifyChannel.runFinished);
    });

    test('legacy-style transitions are ignored in seq mode (no duplicates)', () {
      final p = NotificationPolicy();
      p.evaluate(snap(p2(seq: 1)), appInForeground: false);
      final m = p2(seq: 1);
      m['running'] = true;
      p.evaluate(snap(m), appInForeground: false);
      m['running'] = false;
      expect(p.evaluate(snap(m), appInForeground: false), isEmpty);
    });

    test('same kind and session share a notification id (replace, not stack)', () {
      final p = NotificationPolicy();
      p.evaluate(snap(p2(seq: 1)), appInForeground: false);
      final a = p.evaluate(snap(p2(seq: 2)), appInForeground: false).single;
      final b = p.evaluate(snap(p2(seq: 3)), appInForeground: false).single;
      expect(a.notificationId, b.notificationId);
      expect(a.notificationId, isNonNegative);
    });
  });

  group('NotificationPolicy on a legacy desktop', () {
    test('new approval id notifies once while backgrounded', () {
      final p = NotificationPolicy();
      p.evaluate(snap(legacy()), appInForeground: false);
      final ev = p.evaluate(snap(legacy(approvalId: 'a1')), appInForeground: false);
      expect(ev.single.kind, 'approval');
      expect(ev.single.body, 'Run ls');
      expect(p.evaluate(snap(legacy(approvalId: 'a1')), appInForeground: false), isEmpty);
      expect(p.evaluate(snap(legacy(approvalId: 'a2')), appInForeground: false).length, 1);
    });

    test('an approval already pending at the first snapshot does not notify', () {
      final p = NotificationPolicy();
      expect(p.evaluate(snap(legacy(approvalId: 'a1')), appInForeground: false), isEmpty);
    });

    test('question appearing notifies', () {
      final p = NotificationPolicy();
      p.evaluate(snap(legacy()), appInForeground: false);
      final ev = p.evaluate(snap(legacy(question: true)), appInForeground: false);
      expect(ev.single.kind, 'question');
      expect(ev.single.body, 'Which one?');
      expect(p.evaluate(snap(legacy(question: true)), appInForeground: false), isEmpty);
    });

    test('running true -> false notifies unless the user stopped it', () {
      final p = NotificationPolicy();
      p.evaluate(snap(legacy(running: true)), appInForeground: false);
      final ev = p.evaluate(snap(legacy(running: false)), appInForeground: false);
      expect(ev.single.kind, 'done');
      expect(ev.single.channel, NotifyChannel.runFinished);

      final q = NotificationPolicy();
      q.evaluate(snap(legacy(running: true)), appInForeground: false);
      expect(q.evaluate(snap(legacy(running: false, stopped: true)), appInForeground: false), isEmpty);
    });

    test('nothing while the app is in the foreground', () {
      final p = NotificationPolicy();
      p.evaluate(snap(legacy(running: true)), appInForeground: true);
      expect(p.evaluate(snap(legacy(running: false, approvalId: 'x')), appInForeground: true), isEmpty);
      // and the finished transition is not replayed on backgrounding
      expect(p.evaluate(snap(legacy(running: false, approvalId: 'x')), appInForeground: false), isEmpty);
    });

    test('reset starts over with a fresh baseline', () {
      final p = NotificationPolicy();
      p.evaluate(snap(legacy()), appInForeground: false);
      p.reset();
      expect(p.evaluate(snap(legacy(approvalId: 'a1')), appInForeground: false), isEmpty);
    });
  });

  group('NotificationService', () {
    test('permission is requested only when the toggle is enabled', () async {
      final be = FakeBackend();
      final store = MemoryTicketStore();
      final svc = NotificationService(tickets: store, backend: be);
      await svc.init();
      expect(be.permissionRequests, 0);
      expect(svc.stayConnected.value, isFalse);
      expect(await svc.setStayConnected(true), isTrue);
      expect(be.permissionRequests, 1);
      expect(be.serviceRunning, isTrue);
      expect(svc.stayConnected.value, isTrue);
      expect(store.stayConnected, isTrue);
      expect(await svc.setStayConnected(false), isTrue);
      expect(be.serviceRunning, isFalse);
      expect(store.stayConnected, isFalse);
    });

    test('denied permission keeps the toggle off', () async {
      final be = FakeBackend(permission: false);
      final svc = NotificationService(tickets: MemoryTicketStore(), backend: be);
      await svc.init();
      expect(await svc.setStayConnected(true), isFalse);
      expect(svc.stayConnected.value, isFalse);
      expect(svc.permissionDenied.value, isTrue);
      expect(be.serviceRunning, isFalse);
    });

    test('unsupported platform is a no-op', () async {
      final svc = NotificationService(tickets: MemoryTicketStore(), backend: const NoopNotificationBackend());
      await svc.init();
      expect(svc.supported, isFalse);
      expect(await svc.setStayConnected(true), isFalse);
      svc.onSnapshot(snap(legacy()), foreground: false);
    });

    test('stored toggle restores the service at startup only if permission is already granted', () async {
      final be = FakeBackend();
      final svc = NotificationService(tickets: MemoryTicketStore(stayConnected: true), backend: be);
      await svc.init();
      expect(svc.stayConnected.value, isTrue);
      expect(be.permissionRequests, 0);
      final denied = FakeBackend(permission: false);
      final svc2 = NotificationService(tickets: MemoryTicketStore(stayConnected: true), backend: denied);
      await svc2.init();
      expect(svc2.stayConnected.value, isFalse);
      expect(denied.permissionRequests, 0);
    });

    test('snapshots raise notifications through the backend; tap opens the session', () async {
      final be = FakeBackend()..launch = 'sess-9';
      final svc = NotificationService(tickets: MemoryTicketStore(), backend: be);
      final opened = <String>[];
      await svc.init(onOpenSession: opened.add);
      expect(opened, ['sess-9']);
      svc.onSnapshot(snap(p2(seq: 1)), foreground: false);
      svc.onSnapshot(snap(p2(seq: 2)), foreground: false);
      await Future<void>.delayed(Duration.zero);
      expect(be.shown.length, 1);
    });

    test('ongoing text follows the connection', () async {
      final be = FakeBackend();
      final svc = NotificationService(tickets: MemoryTicketStore(), backend: be);
      await svc.init();
      svc.updateConnection(connected: true, host: 'Desk');
      await svc.setStayConnected(true);
      expect(be.serviceText, 'Mu connected to Desk');
      svc.updateConnection(connected: false, host: 'Desk');
      expect(be.serviceText, 'Mu reconnecting to Desk');
    });
  });

  group('missed alerts', () {
    Map<String, dynamic> att(int seq, List<int> recent, {String epoch = 'e1', String status = 'needs_approval'}) {
      final m = p2(seq: seq);
      final a = m['attention'] as Map<String, dynamic>;
      a['epoch'] = epoch;
      a['recent'] = [
        for (final n in recent) {'seq': n, 'kind': n.isOdd ? 'done' : 'approval', 'session_id': 's1', 'title': 'T$n', 'text': 'x'},
      ];
      m['sessions'] = [
        {'id': 's1', 'title': 'One', 'status': status},
      ];
      return m;
    }

    Future<NotificationService> service(MemoryTicketStore tickets, FakeBackend be) async {
      final svc = NotificationService(tickets: tickets, backend: be);
      await svc.init();
      addTearDown(svc.dispose);
      return svc;
    }

    test('first pairing is a baseline; a later app start raises only what happened since', () async {
      final tickets = MemoryTicketStore();
      final be = FakeBackend();
      (await service(tickets, be)).onSnapshot(snap(att(3, [1, 2, 3])), foreground: false);
      expect(be.shown, isEmpty);
      (await service(tickets, be)).onSnapshot(snap(att(6, [3, 4, 5, 6])), foreground: false);
      expect([for (final e in be.shown) e.title], ['T4', 'T5', 'T6']);
      (await service(tickets, be)).onSnapshot(snap(att(6, [4, 5, 6])), foreground: false);
      expect(be.shown, hasLength(3), reason: 'nothing twice');
    });

    test('in the foreground they count as seen; a restarted desktop starts over; an answered request stays quiet', () async {
      final tickets = MemoryTicketStore();
      final be = FakeBackend();
      final svc = await service(tickets, be);
      svc.onSnapshot(snap(att(1, [1])), foreground: false);
      svc.onSnapshot(snap(att(3, [2, 3])), foreground: true);
      svc.onSnapshot(snap(att(3, [2, 3])), foreground: false);
      expect(be.shown, isEmpty);
      svc.onSnapshot(snap(att(9, [8, 9], epoch: 'e2')), foreground: false);
      expect(be.shown, isEmpty);
      svc.onSnapshot(snap(att(11, [10, 11], epoch: 'e2', status: 'done')), foreground: false);
      expect([for (final e in be.shown) e.title], ['T11'], reason: 'T10 was answered in the meantime');
    });
  });
}
