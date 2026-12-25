import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/transport/ffi_transport.dart';
import 'package:mu_mobile/transport/transport.dart';

class _BytesBinding implements MuBinding, MuBytesBinding, MuConnectDiagnostics {
  @override
  int conn = 0;
  final List<Uint8List> incoming = [];
  String? connectError;
  @override
  ConnectFailure? lastConnectFailure;
  int rawPolls = 0;

  @override
  String? connect(ConnectParams p) {
    conn++;
    return connectError;
  }

  @override
  String? send(String payload) => null;
  @override
  String? pollRaw() {
    rawPolls++;
    return null;
  }

  @override
  Uint8List? pollBytes() => incoming.isEmpty ? null : incoming.removeAt(0);
  @override
  void disconnect() {}

  void push(Map<String, dynamic> ev) => incoming.add(Uint8List.fromList(utf8.encode(jsonEncode({...ev, 'conn': conn}))));
}

const _params = ConnectParams(ticket: 't', deviceName: 'd', keyDir: '/k');

void main() {
  test('bytes binding: small inline and big isolate-decoded events keep order, incl. non-ASCII', () async {
    final b = _BytesBinding();
    final t = FfiTransport(b, isolateThreshold: 200);
    final events = <TransportEvent>[];
    t.events.listen(events.add);
    await t.connect(_params);
    b.push({'type': 'welcome', 'host': 'Büro ✓'});
    b.push({
      'type': 'snapshot',
      'data': {'active_session_id': 's1', 'blob': 'é' * 5000},
    });
    b.push({'type': 'status', 'state': 'disconnected', 'kind': 'network'});
    await t.pump();
    await Future<void>.delayed(Duration.zero);
    expect(events.length, 3);
    expect((events[0] as WelcomeEvent).host, 'Büro ✓');
    expect((events[1] as SnapshotEvent).data['blob'], 'é' * 5000);
    expect(events[2], isA<StatusEvent>());
    expect(b.rawPolls, 0); // never went through the String path
    t.dispose();
  });

  test('malformed bytes are skipped', () async {
    final b = _BytesBinding();
    final t = FfiTransport(b);
    final events = <TransportEvent>[];
    t.events.listen(events.add);
    await t.connect(_params);
    b.incoming.add(Uint8List.fromList([0xff, 0xfe, 0x7b]));
    b.push({'type': 'welcome', 'host': 'h'});
    await t.pump();
    await Future<void>.delayed(Duration.zero);
    expect(events.single, isA<WelcomeEvent>());
    t.dispose();
  });

  test('connect failure details come from the binding (kind/code)', () async {
    final b = _BytesBinding()
      ..connectError = 'bad ticket'
      ..lastConnectFailure = const ConnectFailure(kind: 'protocol', code: 'bad_ticket', error: 'bad ticket');
    final t = FfiTransport(b);
    expect(await t.connect(_params), 'bad ticket');
    expect(t.lastConnectFailure!.code, 'bad_ticket');
    expect(t.lastConnectFailure!.needsRepair, isTrue);
    b.connectError = null;
    await t.connect(_params);
    expect(t.lastConnectFailure, isNull);
    t.dispose();
  });

  test('a plain binding without diagnostics yields a retryable network failure', () async {
    final t = FfiTransport(_PlainBinding());
    expect(await t.connect(_params), 'down');
    expect(t.lastConnectFailure!.kind, 'network');
    expect(t.lastConnectFailure!.fatal, isFalse);
    t.dispose();
  });
}

class _PlainBinding implements MuBinding {
  @override
  int get conn => 1;
  @override
  String? connect(ConnectParams p) => 'down';
  @override
  String? send(String payload) => null;
  @override
  String? pollRaw() => null;
  @override
  void disconnect() {}
}
