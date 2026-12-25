import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/ffi/mu_remote.dart';
import 'package:mu_mobile/protocol/protocol.dart';
import 'package:mu_mobile/state/app_version.dart';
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
    store = MemoryTicketStore(host: 'Desk');
    c = ConnectionController(transport: tr, tickets: store, keyDir: () async => '/keys', scheduler: sched);
  });

  tearDown(() {
    c.dispose();
    tr.dispose();
  });

  group('synchronous connect failures', () {
    test('bad_ticket: needsRepair, no retry, never persisted', () async {
      tr.connectFailure = const ConnectFailure(
          kind: 'protocol', code: 'bad_ticket', error: 'invalid ticket', retryable: true);
      await c.pair('garbage');
      await settle();
      expect(c.state, ConnState.needsRepair);
      expect(c.lastErrorCode, 'bad_ticket');
      expect(c.lastErrorKind, 'protocol');
      expect(sched.pending, 0);
      expect(store.ticket, isNull);
      // the queued status event must not downgrade it to a retry
      expect(tr.connectCalls.length, 1);
    });

    test('a bad pasted ticket does not overwrite the stored valid one', () async {
      store.ticket = 'GOOD';
      await c.init();
      tr.handshake();
      await settle();
      tr.connectFailure = const ConnectFailure(kind: 'protocol', code: 'bad_ticket', error: 'x');
      await c.pair('garbage');
      await settle();
      expect(c.state, ConnState.needsRepair);
      expect(store.ticket, 'GOOD');
    });

    test('a stored malformed ticket is dropped at startup', () async {
      store.ticket = 'garbage';
      tr.connectFailure = const ConnectFailure(kind: 'protocol', code: 'bad_ticket', error: 'x');
      await c.init();
      await settle();
      expect(c.state, ConnState.needsRepair);
      expect(store.ticket, isNull);
    });

    test('key_corrupt is fatal: offline, no retry', () async {
      store.ticket = 'T';
      tr.connectFailure = const ConnectFailure(kind: 'internal', code: 'key_corrupt', error: 'key', retryable: false);
      await c.init();
      await settle();
      expect(c.state, ConnState.offline);
      expect(c.lastErrorKind, 'internal');
      expect(sched.pending, 0);
      expect(store.ticket, 'T');
    });

    test('key_* codes are fatal even if the native layer says retryable', () {
      expect(ConnectFailure.fromJson({'kind': 'internal', 'code': 'key_unreadable', 'retryable': true}).retryable,
          isFalse);
      expect(ConnectFailure.fromJson({'kind': 'protocol', 'code': 'bad_ticket'}).needsRepair, isTrue);
      expect(ConnectFailure.fromJson({'kind': 'auth'}).needsRepair, isTrue);
      expect(ConnectFailure.fromJson({'kind': 'network', 'error': 'down'}).fatal, isFalse);
    });

    test('a network failure still retries; the queued duplicate adds nothing', () async {
      store.ticket = 'T';
      tr.connectError = 'down';
      await c.init();
      await settle();
      expect(c.state, ConnState.reconnecting);
      expect(sched.pendingDelays.length, 1);
      expect(c.attempt, 1);
    });

    test('a stronger queued status upgrades an earlier retryable report', () async {
      store.ticket = 'T';
      tr.connectError = 'down';
      await c.init();
      await settle();
      expect(c.state, ConnState.reconnecting);
      tr.emitStatus('error', kind: 'internal', retryable: false, error: 'fatal');
      await settle();
      expect(c.state, ConnState.offline);
      expect(sched.pending, 0);
    });
  });

  group('liveness probe on resume', () {
    Future<void> connect() async {
      store.ticket = 'T';
      await c.init();
      tr.handshake();
      await settle();
      expect(c.state, ConnState.connected);
    }

    test('backgrounded > 30 s: a state probe is sent; failure forces a reconnect', () async {
      await connect();
      tr.responder = (a, p) => a == 'state' ? Reply.failure('timeout') : null;
      c.setForeground(false);
      sched.advance(const Duration(seconds: 31));
      c.setForeground(true);
      await settle();
      await settle();
      expect(tr.sentOf('state').length, 1);
      expect(tr.connectCalls.length, 2);
      expect(c.state, ConnState.reconnecting);
    });

    test('a healthy probe does not reconnect', () async {
      await connect();
      c.setForeground(false);
      sched.advance(const Duration(seconds: 31));
      c.setForeground(true);
      await settle();
      expect(tr.sentOf('state').length, 1);
      expect(tr.connectCalls.length, 1);
      expect(c.state, ConnState.connected);
    });

    test('short background or foreground service: no probe', () async {
      await connect();
      c.setForeground(false);
      sched.advance(const Duration(seconds: 10));
      c.setForeground(true);
      await settle();
      expect(tr.sentOf('state'), isEmpty);
      c.setKeepAlive(true);
      c.setForeground(false);
      sched.advance(const Duration(minutes: 5));
      c.setForeground(true);
      await settle();
      expect(tr.sentOf('state'), isEmpty);
    });
  });

  group('misc', () {
    test('app version defaults to the pubspec version constant', () {
      expect(kAppVersion, '0.3.0');
      expect(c.appVersion, kAppVersion);
      expect(const ConnectParams(ticket: 't', deviceName: 'd', keyDir: 'k').appVersion, kAppVersion);
    });

    test('client caps include bypass and attention (PROTOCOL.md)', () {
      expect(kClientCaps, containsAll(['bypass', 'attention']));
    });

    test('ABI check: only the expected version loads', () {
      expect(() => checkMuAbi(kExpectedMuAbi), returnsNormally);
      expect(() => checkMuAbi(1), throwsA(isA<MuAbiMismatch>()));
      expect(() => checkMuAbi(0), throwsA(isA<MuAbiMismatch>()));
      final f = MuAbiMismatch(3).failure;
      expect(f.fatal, isTrue);
      expect(f.code, 'abi_mismatch');
      expect(f.kind, 'internal');
    });
  });
}
