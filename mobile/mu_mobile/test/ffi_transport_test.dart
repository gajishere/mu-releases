import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/transport/ffi_transport.dart';
import 'package:mu_mobile/transport/scheduler.dart';
import 'package:mu_mobile/transport/transport.dart';

class FakeBinding implements MuBinding {
  @override
  int conn = 0;
  final List<String> incoming = [];
  final List<Map<String, dynamic>> sentCmds = [];
  String? sendError;
  String? connectError;
  int disconnects = 0;

  @override
  String? connect(ConnectParams p) {
    conn++;
    return connectError;
  }

  @override
  String? send(String payload) {
    if (sendError != null) return sendError;
    sentCmds.add(jsonDecode(payload) as Map<String, dynamic>);
    return null;
  }

  @override
  String? pollRaw() => incoming.isEmpty ? null : incoming.removeAt(0);

  @override
  void disconnect() => disconnects++;

  void push(Map<String, dynamic> ev, {int? connId}) {
    incoming.add(jsonEncode({...ev, 'conn': connId ?? conn}));
  }
}

const _params = ConnectParams(ticket: 't', deviceName: 'd', keyDir: '/k');

void main() {
  late FakeBinding b;
  late FakeScheduler sched;
  late FfiTransport t;
  late List<TransportEvent> events;

  setUp(() async {
    b = FakeBinding();
    sched = FakeScheduler();
    t = FfiTransport(b, scheduler: sched);
    events = [];
    t.events.listen(events.add);
    await t.connect(_params);
  });

  tearDown(() => t.dispose());

  Future<void> flush() async {
    await t.pump();
    await Future<void>.delayed(Duration.zero);
  }

  test('a prompt with an attachment is sent', () async {
    final f = t.request('send_prompt', {
      'text': 'look',
      'attachments': [
        {'name': 'a.png', 'mime_type': 'image/png', 'is_image': true, 'base64_data': 'AAAA'},
      ],
    });
    for (var i = 0; i < 200 && b.sentCmds.isEmpty; i++) {
      await Future<void>.delayed(const Duration(milliseconds: 10));
    }
    expect(b.sentCmds, hasLength(1));
    expect(((b.sentCmds.single['params'] as Map)['attachments'] as List).single['base64_data'], 'AAAA');
    b.push({'type': 'reply', 'id': b.sentCmds.single['id'], 'data': {'ok': true}});
    await flush();
    expect((await f).ok, isTrue);
  });

  test('reply is correlated by id and resolves the request', () async {
    final f1 = t.request('stop', {'a': 1});
    final f2 = t.request('state', {});
    await Future<void>.delayed(Duration.zero);
    expect(b.sentCmds.length, 2);
    final id1 = b.sentCmds[0]['id'];
    final id2 = b.sentCmds[1]['id'];
    expect(id1, isNot(id2));
    // Answer out of order.
    b.push({'type': 'reply', 'id': id2, 'data': {'ok': true, 'who': 2}});
    b.push({'type': 'reply', 'id': id1, 'data': {'ok': false, 'error': 'nope'}});
    await flush();
    final r2 = await f2;
    final r1 = await f1;
    expect(r2.ok, isTrue);
    expect(r2.data['who'], 2);
    expect(r1.ok, isFalse);
    expect(r1.error, 'nope');
  });

  test('timeout resolves with error timeout (fake time)', () async {
    final f = t.request('stop', {}, timeout: const Duration(seconds: 5));
    await Future<void>.delayed(Duration.zero);
    sched.advance(const Duration(seconds: 4));
    var done = false;
    unawaited(f.then((_) => done = true));
    await Future<void>.delayed(Duration.zero);
    expect(done, isFalse);
    sched.advance(const Duration(seconds: 2));
    final r = await f;
    expect(r.isTimeout, isTrue);
    // A late reply is ignored without error.
    b.push({'type': 'reply', 'id': b.sentCmds.first['id'], 'data': {'ok': true}});
    await flush();
  });

  test('send errors resolve immediately', () async {
    b.sendError = 'not_connected';
    final r = await t.request('stop', {});
    expect(r.error, 'not_connected');
    expect(r.isDisconnected, isTrue);
  });

  test('disconnect fails pending requests', () async {
    final f = t.request('stop', {});
    await Future<void>.delayed(Duration.zero);
    await t.disconnect();
    final r = await f;
    expect(r.error, 'disconnected');
    expect(b.disconnects, 1);
  });

  test('terminal status fails pending and is forwarded', () async {
    final f = t.request('stop', {});
    await Future<void>.delayed(Duration.zero);
    b.push({'type': 'status', 'state': 'disconnected', 'kind': 'network', 'retryable': true});
    await flush();
    expect((await f).error, 'disconnected');
    final st = events.whereType<StatusEvent>().single;
    expect(st.isTerminal, isTrue);
    expect(st.kind, 'network');
  });

  test('events of an older conn are ignored', () async {
    b.push({'type': 'welcome', 'host': 'old'}, connId: 0);
    b.push({'type': 'snapshot', 'data': {'x': 1}}, connId: 99);
    b.push({'type': 'welcome', 'host': 'new', 'proto': 2, 'caps': ['ctx']});
    await flush();
    final w = events.whereType<WelcomeEvent>().toList();
    expect(w.length, 1);
    expect(w.single.host, 'new');
    expect(w.single.caps.ctx, isTrue);
    expect(events.whereType<SnapshotEvent>(), isEmpty);
  });

  test('stale connection reply does not resolve a request of the new connection', () async {
    final f = t.request('stop', {});
    await Future<void>.delayed(Duration.zero);
    final id = b.sentCmds.first['id'];
    b.push({'type': 'reply', 'id': id, 'data': {'ok': true}}, connId: 0);
    await flush();
    var done = false;
    unawaited(f.then((_) => done = true));
    await Future<void>.delayed(Duration.zero);
    expect(done, isFalse);
    b.push({'type': 'reply', 'id': id, 'data': {'ok': true}});
    await flush();
    expect((await f).ok, isTrue);
  });

  test('reconnect fails requests of the previous connection', () async {
    final f = t.request('stop', {});
    await Future<void>.delayed(Duration.zero);
    await t.connect(_params);
    expect((await f).error, 'disconnected');
    expect(b.conn, 2);
  });

  test('snapshot, error and other lines are decoded in order', () async {
    b.push({'type': 'snapshot', 'data': {'active_session_id': 's1'}});
    b.push({'type': 'error', 'error': 'bad', 'kind': 'auth', 'retryable': false});
    b.push({'type': 'weird'});
    b.incoming.add('not json');
    b.push({'type': 'snapshot', 'data': {'active_session_id': 's2'}});
    await flush();
    expect(events.map((e) => e.runtimeType.toString()),
        ['SnapshotEvent', 'ErrorEvent', 'OtherEvent', 'SnapshotEvent']);
    expect((events.last as SnapshotEvent).data['active_session_id'], 's2');
    expect((events[1] as ErrorEvent).isAuth, isTrue);
  });

  test('large lines decode off-isolate and keep event order', () async {
    final big = 'x' * 200;
    final tr = FfiTransport(b, scheduler: sched, isolateThreshold: 100);
    final ev = <TransportEvent>[];
    tr.events.listen(ev.add);
    await tr.connect(_params);
    b.push({'type': 'welcome', 'host': 'h'});
    b.push({'type': 'snapshot', 'data': {'pad': big, 'n': 1}});
    b.push({'type': 'snapshot', 'data': {'n': 2}});
    await tr.pump();
    await Future<void>.delayed(Duration.zero);
    expect(ev.length, 3);
    expect(ev[0], isA<WelcomeEvent>());
    expect((ev[1] as SnapshotEvent).data['n'], 1);
    expect((ev[2] as SnapshotEvent).data['n'], 2);
    tr.dispose();
  });

  test('a disconnect while a large line is decoding drops it', () async {
    final gate = Completer<Object?>();
    final tr = FfiTransport(b, scheduler: sched, isolateThreshold: 10, bigDecoder: (_) => gate.future);
    final ev = <TransportEvent>[];
    tr.events.listen(ev.add);
    await tr.connect(_params);
    b.push({'type': 'snapshot', 'data': {'pad': 'y' * 50}});
    final pumping = tr.pump();
    await tr.disconnect();
    gate.complete({'type': 'snapshot', 'data': {'n': 1}, 'conn': b.conn});
    await pumping;
    await Future<void>.delayed(Duration.zero);
    expect(ev, isEmpty);
    tr.dispose();
  });

  test('off screen it polls once a second, and catches up at once when shown again', () async {
    t.hidden = true;
    b.push({'type': 'welcome', 'host': 'h'});
    sched.advance(const Duration(milliseconds: 900));
    await Future<void>.delayed(Duration.zero);
    expect(events, isEmpty);
    sched.advance(const Duration(milliseconds: 200));
    await Future<void>.delayed(Duration.zero);
    expect(events.length, 1);
    b.push({'type': 'welcome', 'host': 'h'});
    t.hidden = false;
    await Future<void>.delayed(Duration.zero);
    expect(events.length, 2);
  });

  test('poll timer drives pump', () async {
    b.push({'type': 'welcome', 'host': 'h'});
    sched.advance(const Duration(milliseconds: 60));
    await Future<void>.delayed(Duration.zero);
    expect(events.whereType<WelcomeEvent>().length, 1);
  });
}
