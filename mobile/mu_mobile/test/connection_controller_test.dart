import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/state/connection_controller.dart';
import 'package:mu_mobile/state/ticket_store.dart';
import 'package:mu_mobile/transport/fake_transport.dart';
import 'package:mu_mobile/transport/scheduler.dart';
import 'package:mu_mobile/transport/transport.dart';

void main() {
  late FakeTransport tr;
  late FakeScheduler sched;
  late MemoryTicketStore store;
  late ConnectionController c;

  Future<void> settle() => Future<void>.delayed(Duration.zero);

  setUp(() {
    tr = FakeTransport();
    sched = FakeScheduler();
    store = MemoryTicketStore(ticket: 'TICKET', host: 'Desk');
    c = ConnectionController(
      transport: tr,
      tickets: store,
      keyDir: () async => '/keys',
      scheduler: sched,
    );
  });

  tearDown(() {
    c.dispose();
    tr.dispose();
  });

  test('no ticket -> unpaired, no connect', () async {
    store.ticket = null;
    await c.init();
    expect(c.state, ConnState.unpaired);
    expect(tr.connectCalls, isEmpty);
  });

  test('init with ticket connects and reaches connected on welcome', () async {
    await c.init();
    expect(c.state, ConnState.connecting);
    expect(tr.connectCalls.single.ticket, 'TICKET');
    expect(tr.connectCalls.single.keyDir, '/keys');
    expect(c.host, 'Desk');
    tr.handshake();
    await settle();
    expect(c.state, ConnState.connected);
    expect(c.host, 'Fake Desktop');
    expect(store.host, 'Fake Desktop');
    expect(c.attempt, 0);
  });

  test('backoff doubles up to 60 s and resets after connect', () async {
    expect([for (var i = 0; i < 8; i++) ConnectionController.backoff(i).inSeconds], [2, 4, 8, 16, 32, 60, 60, 60]);
    await c.init();
    final delays = <Duration>[];
    for (var i = 0; i < 4; i++) {
      tr.emitStatus('error', kind: 'network', error: 'down');
      await settle();
      expect(c.state, ConnState.reconnecting);
      delays.add(sched.pendingDelays.single);
      sched.advance(delays.last);
      await settle();
    }
    expect(delays.map((d) => d.inSeconds), [2, 4, 8, 16]);
    expect(tr.connectCalls.length, 5);
    tr.handshake();
    await settle();
    expect(c.state, ConnState.connected);
    expect(c.attempt, 0);
    tr.emitStatus('disconnected', kind: 'stale');
    await settle();
    expect(sched.pendingDelays.single.inSeconds, 2);
  });

  test('duplicate failure reports for one attempt schedule one retry', () async {
    tr.connectError = 'boom';
    await c.init(); // connect() returns the error AND emits a status error
    await settle();
    expect(c.state, ConnState.reconnecting);
    expect(sched.pending, 1);
    expect(c.attempt, 1);
  });

  test('auth failure stops retrying and asks to re-pair', () async {
    await c.init();
    tr.handshake();
    await settle();
    tr.emitStatus('disconnected', kind: 'auth', retryable: false, error: 'revoked');
    await settle();
    expect(c.state, ConnState.needsRepair);
    expect(c.lastErrorKind, 'auth');
    expect(sched.pending, 0);
    sched.advance(const Duration(minutes: 5));
    await settle();
    expect(tr.connectCalls.length, 1);
    // ticket is kept so the user can see/retry; re-pairing replaces it
    expect(store.ticket, 'TICKET');
    await c.pair('NEW');
    expect(store.ticket, 'NEW');
    expect(c.state, ConnState.connecting);
    expect(tr.connectCalls.last.ticket, 'NEW');
  });

  test('auth error line (desktop error event) also stops', () async {
    await c.init();
    tr.emit(const ErrorEvent(kind: 'auth', code: 'revoked', error: 'device revoked', retryable: false));
    await settle();
    expect(c.state, ConnState.needsRepair);
    // a failed connect() return that raced the auth status does not reschedule
    tr.emitStatus('error', kind: 'auth', retryable: false);
    await settle();
    expect(sched.pending, 0);
  });

  test('non-retryable non-auth failure goes offline without retries', () async {
    await c.init();
    tr.emitStatus('error', kind: 'internal', retryable: false, error: 'key_corrupt');
    await settle();
    expect(c.state, ConnState.offline);
    expect(sched.pending, 0);
    await c.retryNow();
    expect(tr.connectCalls.length, 2);
  });

  test('background pauses retries; foreground resumes immediately', () async {
    await c.init();
    tr.handshake();
    await settle();
    c.setForeground(false);
    tr.emitStatus('disconnected', kind: 'network');
    await settle();
    expect(c.state, ConnState.offline);
    expect(sched.pending, 0);
    sched.advance(const Duration(minutes: 3));
    await settle();
    expect(tr.connectCalls.length, 1);
    c.setForeground(true);
    await settle();
    expect(tr.connectCalls.length, 2);
    expect(c.state, ConnState.reconnecting);
  });

  test('a scheduled retry is cancelled when the app goes to background', () async {
    await c.init();
    tr.emitStatus('error', kind: 'network');
    await settle();
    expect(c.state, ConnState.reconnecting);
    c.setForeground(false);
    expect(c.state, ConnState.offline);
    expect(sched.pending, 0);
  });

  test('with the foreground service on, retries continue in background', () async {
    await c.init();
    c.setKeepAlive(true);
    c.setForeground(false);
    tr.emitStatus('error', kind: 'network');
    await settle();
    expect(c.state, ConnState.reconnecting);
    sched.advance(const Duration(seconds: 2));
    await settle();
    expect(tr.connectCalls.length, 2);
    // turning the service off while backgrounded pauses again
    tr.emitStatus('error', kind: 'network');
    await settle();
    c.setKeepAlive(false);
    expect(c.state, ConnState.offline);
  });

  test('turning the service on while offline in background resumes', () async {
    await c.init();
    c.setForeground(false);
    tr.emitStatus('error', kind: 'network');
    await settle();
    expect(c.state, ConnState.offline);
    c.setKeepAlive(true);
    await settle();
    expect(tr.connectCalls.length, 2);
  });

  test('forget clears the ticket and returns to unpaired', () async {
    await c.init();
    tr.handshake();
    await settle();
    await c.forget();
    expect(c.state, ConnState.unpaired);
    expect(store.ticket, isNull);
    expect(store.host, isNull);
    expect(tr.disconnectCalls, 1);
    expect(c.host, '');
    // late events after forgetting are ignored
    tr.emitStatus('disconnected', kind: 'network');
    await settle();
    expect(c.state, ConnState.unpaired);
    expect(sched.pending, 0);
  });

  test('pair trims, persists and connects; empty is ignored', () async {
    store.ticket = null;
    await c.init();
    await c.pair('   ');
    expect(tr.connectCalls, isEmpty);
    await c.pair('  abc  ');
    expect(store.ticket, 'abc');
    expect(tr.connectCalls.single.ticket, 'abc');
  });
}
