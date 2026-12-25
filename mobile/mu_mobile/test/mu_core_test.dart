import 'dart:async';
import 'dart:ui' show AppLifecycleState;

import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';
import 'package:mu_mobile/state/connection_controller.dart';
import 'package:mu_mobile/state/mu_core.dart';
import 'package:mu_mobile/state/notification_backend.dart';
import 'package:mu_mobile/transport/transport.dart';
import 'package:mu_mobile/state/notification_service.dart';
import 'package:mu_mobile/state/session_store.dart';
import 'package:mu_mobile/state/ticket_store.dart';
import 'package:mu_mobile/transport/fake_transport.dart';
import 'package:mu_mobile/transport/scheduler.dart';

import 'support/ext_backend.dart';
import 'support/samples.dart';

class _LogBackend extends ExtBackend {
  _LogBackend(this.log);
  final List<String> log;
  @override
  Future<void> init(void Function(String sessionId) onTap) async {
    log.add('notifications.init');
    await gate?.future;
  }

  /// Holds [init] until completed.
  Completer<void>? gate;
}

class _LogTickets extends MemoryTicketStore {
  _LogTickets(this.log, {super.ticket});
  final List<String> log;
  @override
  Future<String?> loadTicket() async {
    log.add('tickets.load');
    return super.loadTicket();
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late FakeTransport tr;
  late FakeScheduler sched;
  late _LogBackend be;
  late List<String> log;
  late MuCore core;

  Future<void> settle() => Future<void>.delayed(Duration.zero);

  MuCore build({String? launch, String? ticket = 'T', bool stay = false}) {
    log = [];
    tr = FakeTransport();
    sched = FakeScheduler();
    be = _LogBackend(log)..launch = launch;
    final tickets = _LogTickets(log, ticket: ticket)..stayConnected = stay;
    final store = SessionStore(transport: tr, scheduler: sched);
    return MuCore(
      transport: tr,
      store: store,
      tickets: tickets,
      connection: ConnectionController(
        transport: tr,
        tickets: tickets,
        keyDir: () async => '/k',
        scheduler: sched,
        probe: () => store.send(MuCommand.state(), timeout: const Duration(seconds: 5)),
      ),
      notifications: NotificationService(tickets: tickets, backend: be, scheduler: sched),
    );
  }

  tearDown(() => core.dispose());

  test('start: notifications and the connection are both started, once', () async {
    core = build();
    await core.start();
    expect(log, ['notifications.init', 'tickets.load']);
    expect(tr.connectCalls.length, 1);
    // starting again is a no-op
    await core.start();
    expect(tr.connectCalls.length, 1);
  });

  test('slow notification plugins do not hold back the connection, and no missed alert is lost', () async {
    core = build();
    be
      ..gate = Completer()
      ..current = NotifPermission.granted;
    await core.tickets.saveText(NotificationService.prefHandled, 'e1 3');
    await core.start();
    expect(tr.connectCalls.length, 1);
    core.didChangeAppLifecycleState(AppLifecycleState.paused);
    final snap = proto2Snapshot(attentionSeq: 4);
    (snap['caps'] as List).add('missed');
    final att = snap['attention'] as Map;
    att['recent'] = [Map.of(att)];
    att['epoch'] = 'e1';
    tr.handshake(snapshot: snap);
    await settle();
    expect(core.store.current.activeSessionId, isNotEmpty);
    expect(be.shown, isEmpty); // what was already shown is only known after init
    be.gate!.complete();
    await settle();
    await settle();
    expect(be.shown.length, 1);
  });

  test('cold-start notification tap opens the session once, after the first connected snapshot', () async {
    core = build(launch: 's2');
    await core.start();
    await settle(); // the notification setup finishes on its own
    expect(core.pendingSession, 's2');
    expect(tr.sentOf('select_session'), isEmpty); // not connected yet: would be refused

    tr.emit(const WelcomeEvent(host: 'Desk'));
    await settle();
    expect(tr.sentOf('select_session'), isEmpty); // connected, but no snapshot yet
    tr.emitSnapshot(proto2Snapshot());
    await settle();
    expect(tr.sentOf('select_session').length, 1);
    expect(tr.sentOf('select_session').single.params['session_id'], 's2');
    expect(core.pendingSession, isNull);

    tr.emitSnapshot(proto2Snapshot(attentionSeq: 2));
    await settle();
    expect(tr.sentOf('select_session').length, 1); // applied once
  });

  test('a tap while connected selects immediately; a tap on the active session sends nothing', () async {
    core = build();
    await core.start();
    tr.handshake(snapshot: proto2Snapshot());
    await settle();
    core.openSession('s1'); // already active
    expect(tr.sentOf('select_session'), isEmpty);
    core.openSession('s7');
    expect(tr.sentOf('select_session').single.params['session_id'], 's7');
  });

  test('forget drops a pending tap', () async {
    core = build(launch: 's2');
    await core.start();
    await settle(); // the notification setup finishes on its own
    expect(core.pendingSession, 's2');
    await core.forget();
    expect(core.pendingSession, isNull);
    tr.handshake(snapshot: proto2Snapshot());
    await settle();
    expect(tr.sentOf('select_session'), isEmpty);
  });

  test('connecting never asks for the notification permission', () async {
    core = build();
    await core.start();
    expect(be.requests, 0);
    tr.handshake(snapshot: proto2Snapshot());
    await settle();
    expect(be.requests, 0);
    core.didChangeAppLifecycleState(AppLifecycleState.paused);
    core.didChangeAppLifecycleState(AppLifecycleState.resumed);
    expect(be.requests, 0);
  });

  test('fatal link failure stops the stay-connected service', () async {
    core = build(stay: true);
    be.current = NotifPermission.granted;
    await core.start();
    await settle(); // the notification setup finishes on its own
    expect(core.notifications.stayConnected.value, isTrue);
    expect(core.connection.keepAlive, isTrue);
    tr.emitStatus('error', kind: 'auth', retryable: false, error: 'revoked');
    await settle();
    await settle();
    expect(core.connection.state, ConnState.needsRepair);
    expect(be.serviceRunning, isFalse);
    expect(core.notifications.stayConnected.value, isFalse);
    expect(core.connection.keepAlive, isFalse);
  });

  test('dispose cancels timers and subscriptions; nothing touches disposed notifiers afterwards', () async {
    core = build(stay: true);
    be.current = NotifPermission.granted;
    await core.start();
    tr.emitStatus('error', kind: 'network', error: 'down'); // schedules a retry
    await settle();
    expect(sched.pending, greaterThan(0));

    tr.holdReplies = true;
    final inflight = core.store.refresh(); // reply lands after dispose
    await settle();

    core.dispose();
    expect(sched.pending, 0);

    tr.releaseHeld();
    await inflight;

    // late callbacks of every kind: none may throw
    core.didChangeAppLifecycleState(AppLifecycleState.paused);
    core.openSession('x');
    expect(core.pendingSession, isNull);
    tr.emitSnapshot(proto2Snapshot());
    tr.emitStatus('error', kind: 'network');
    await settle();
    core.dispose(); // idempotent
    expect(tr.disconnectCalls, 0); // dispose does not talk to the desktop
  });
}
