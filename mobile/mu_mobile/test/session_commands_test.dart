import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';
import 'package:mu_mobile/state/session_store.dart';
import 'package:mu_mobile/transport/fake_transport.dart';
import 'package:mu_mobile/transport/scheduler.dart';

import 'support/samples.dart';

void main() {
  late FakeTransport tr;
  late SessionStore store;

  Future<void> settle() => Future<void>.delayed(Duration.zero);

  setUp(() async {
    tr = FakeTransport();
    store = SessionStore(transport: tr, scheduler: FakeScheduler());
    tr.emitSnapshot(proto2Snapshot());
    await settle();
  });

  tearDown(() {
    store.dispose();
    tr.dispose();
  });

  test('explicit sessionId overrides the current one on every command helper', () async {
    expect(store.sessionId, 's1');
    await store.sendPrompt('hi', sessionId: 'old');
    await store.stop(sessionId: 'old');
    await store.continueRun(sessionId: 'old');
    await store.cancelWorker('w1', sessionId: 'old');
    await store.approve(true, requestId: 'ap-old', sessionId: 'old');
    await store.answerQuestion(const [], sessionId: 'old');
    await store.compact(sessionId: 'old');
    await store.setPlanMode(true, sessionId: 'old');
    await store.setStageModel(0, 'm', 'high', sessionId: 'old');
    for (final s in tr.sent.where((s) => s.action != 'state')) {
      expect(s.params['session_id'], 'old', reason: s.action);
    }
    expect(tr.sentOf('approve').single.params['request_id'], 'ap-old');
  });

  test('old entry points still use the current session', () async {
    await store.sendPrompt('hi');
    await store.stop();
    expect(tr.sentOf('send_prompt').single.params['session_id'], 's1');
    expect(tr.sentOf('stop').single.params['session_id'], 's1');
  });

  test('drafts are per session, in memory', () {
    expect(store.draftFor('a'), '');
    store.setDraft('a', 'hello');
    store.setDraft('b', 'world');
    expect(store.draftFor('a'), 'hello');
    expect(store.draftFor('b'), 'world');
    store.setDraft('a', '');
    expect(store.draftFor('a'), '');
    store.clearDraft('b');
    expect(store.draftFor('b'), '');
    store.setDraft('c', 'x');
    store.reset();
    expect(store.draftFor('c'), '');
  });

  test('prompt timeout is never shorter than the native 15 s + 1 s/100 KB (cap 180 s)', () {
    expect(SessionStore.promptTimeout(0).inSeconds, greaterThanOrEqualTo(20));
    expect(SessionStore.promptTimeout(1024 * 1024).inSeconds, greaterThanOrEqualTo(15 + 11));
    expect(SessionStore.promptTimeout(23 * 1024 * 1024).inSeconds, greaterThanOrEqualTo(180));
    expect(SessionStore.promptTimeout(500 * 1024 * 1024).inSeconds, 190);
  });

  test('a timed-out send_prompt is uncertain and refreshes the state', () async {
    tr.responder = (a, p) => a == 'send_prompt' ? Reply.failure('timeout') : null;
    final r = await store.sendPrompt('hi');
    expect(r.ok, isFalse);
    expect(r.isTimeout, isTrue);
    expect(r.uncertain, isTrue);
    await settle();
    expect(tr.sentOf('state'), isNotEmpty);
  });

  test('disconnect is uncertain; a definite failure is not', () async {
    tr.responder = (a, p) => a == 'send_prompt' ? Reply.failure('disconnected') : null;
    expect((await store.sendPrompt('hi')).uncertain, isTrue);
    tr.responder = (a, p) => a == 'send_prompt' ? Reply.failure('not_connected') : null;
    expect((await store.sendPrompt('hi')).uncertain, isFalse);
    tr.responder = (a, p) => a == 'send_prompt' ? Reply.failure('session_mismatch') : null;
    expect((await store.sendPrompt('hi')).uncertain, isFalse);
  });

  test('replies after dispose are ignored (no notifier use after dispose)', () async {
    tr.holdReplies = true;
    final f = store.sendPrompt('hi');
    await settle();
    store.dispose();
    tr.releaseHeld();
    final r = await f;
    expect(r.ok, isTrue);
    expect((await store.refresh()).error, 'closed');
    store.applySnapshot(proto2Snapshot()); // no throw
  });

  test('encodeAttachment: inline and isolate paths produce the same base64', () async {
    final small = Uint8List.fromList(List.generate(100, (i) => i));
    final big = Uint8List.fromList(List.generate(200 * 1024, (i) => i % 251));
    final a = await encodeAttachment(name: 'a.bin', mimeType: 'application/octet-stream', bytes: small);
    expect(a['name'], 'a.bin');
    expect(a['is_image'], isFalse);
    final viaIsolate = await encodeAttachment(
        name: 'b', mimeType: 'x/y', bytes: big, isImage: true, inlineLimit: 1024);
    final inline = await encodeAttachment(name: 'b', mimeType: 'x/y', bytes: big, inlineLimit: 1 << 30);
    expect(viaIsolate['base64_data'], inline['base64_data']);
    expect(viaIsolate['is_image'], isTrue);
  });
}
