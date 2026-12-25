import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';

import 'support/samples.dart';

void main() {
  group('tolerant helpers', () {
    test('default on wrong shapes', () {
      expect(asStr(null), '');
      expect(asStr(5), '5');
      expect(asStr([1]), '');
      expect(asInt('7'), 7);
      expect(asInt(double.nan), 0);
      expect(asInt({}), 0);
      expect(asDouble('x', 1.5), 1.5);
      expect(asBool('true'), false);
      expect(asList('x'), isEmpty);
      expect(asMap([1]), isEmpty);
      expect(asMap({1: 2}), {'1': 2});
      expect(mapsOf([1, {'a': 1}, null]).length, 1);
    });
  });

  group('snapshot parsing', () {
    test('a session without a folder says so once', () {
      final m = {'id': 'a', 'project': 'No folder', 'branch': 'no folder'};
      expect(SessionSummary.parse(m).branch, '');
      expect(ActiveSession.parse(m).branch, '');
      expect(SessionSummary.parse({'id': 'a', 'branch': 'main'}).branch, 'main');
    });

    test('empty object never throws and is legacy', () {
      final s = MuSnapshot.parse(<String, dynamic>{});
      expect(s.isLegacy, isTrue);
      expect(s.active, isNull);
      expect(s.sessions, isEmpty);
      for (final junk in <Object?>[null, 5, 'x', [], [1, 2], true]) {
        expect(() => MuSnapshot.parse(junk), returnsNormally);
      }
    });

    test('legacy snapshot: caps all off, fields parsed', () {
      final s = MuSnapshot.parse(legacySnapshot(approval: {'id': 'a1', 'title': 'T', 'command': 'ls'}));
      expect(s.caps.isLegacy, isTrue);
      for (final c in ['ctx', 'lead', 'activity', 'delegated', 'git', 'queue', 'sessions_meta', 'models', 'reply_errors']) {
        expect(s.caps.has(c), isFalse, reason: c);
      }
      expect(s.caps.ctx, isFalse);
      expect(s.activeSessionId, 's1');
      expect(s.sessions.single.status, 'idle');
      final a = s.active!;
      expect(a.entries.length, 3);
      expect(a.entries[0], isA<PromptEntry>());
      expect((a.entries[1] as TurnEntry).tools.single.verb, 'Read');
      expect((a.entries[2] as NoteEntry).isError, isTrue);
      expect(a.checklist.map((c) => c.status), [ChecklistStatus.done, ChecklistStatus.inProgress, ChecklistStatus.failed]);
      expect(a.workers.single.changedFiles, 2);
      expect(a.workers.single.activity, isNull);
      expect(a.approval!.id, 'a1');
      expect(a.approval!.dangerous, isFalse);
      expect(a.context, isNull);
      expect(a.lead, isNull);
      expect(s.quotas.claude!.fiveHour!.usedPct, 12);
      expect(s.quotas.codex, isNull);
      expect(s.attention, isNull);
      expect(s.serverNowMs, isNull);
    });

    test('proto 2 snapshot: every new field', () {
      final s = MuSnapshot.parse(proto2Snapshot());
      expect(s.caps.proto, 2);
      expect(s.caps.ctx && s.caps.lead && s.caps.activity && s.caps.delegated, isTrue);
      expect(s.caps.sessionsMeta && s.caps.models && s.caps.replyErrors && s.caps.queue && s.caps.git, isTrue);
      expect(s.serverNowMs, 1000000);
      expect(s.sessions.single.pinned, isTrue);
      expect(s.sessions.single.status, 'running');
      final a = s.active!;
      expect(a.queued, 2);
      expect(a.context!.pct, 0.5);
      expect(a.lead!.wait, 'tool');
      expect(a.lead!.toolVerb, 'Bash');
      expect(a.lead!.toolSinceMs, 500);
      expect(a.activity!.tracks.single.segs.last.endMs, isNull);
      expect(a.activity!.tools.single.verb, 'Bash');
      expect(a.diff!.top.single.path, 'src/a.rs');
      expect(a.delegated.single.lastTool!.verb, 'Edit');
      expect(a.delegated.single.hasError, isFalse);
      expect(a.workers.single.activity!.recent.single.tool, 'Read');
      expect(a.workers.single.tokens, 321);
      expect(a.approval!.dangerous, isTrue);
      expect(a.approval!.origin, 'lead');
      expect(a.approval!.queued, 1);
      expect(a.question!.items.single.multiSelect, isTrue);
      expect((a.entries[1] as TurnEntry).tokensPerSec, 42.5);
      expect(s.attention!.seq, 1);
      expect(s.attention!.kind, 'approval');
      expect(s.bypass, isFalse);
    });

    test('bypass flag and truncated_older', () {
      final m = proto2Snapshot()..['bypass'] = true;
      (m['active_session'] as Map<String, dynamic>)['truncated_older'] = true;
      final s = MuSnapshot.parse(m);
      expect(s.bypass, isTrue);
      expect(s.active!.truncatedOlder, isTrue);
    });

    test('fuzzed wrong-typed fields never throw', () {
      final rnd = Random(42);
      Object? mutate(Object? v) {
        final r = rnd.nextInt(100);
        if (r < 12) {
          return <Object?>[null, 7, 'str', true, [], {}, 3.5, [1, 'a', null], {'x': []}][rnd.nextInt(9)];
        }
        if (v is Map) return {for (final e in v.entries) e.key: mutate(e.value)};
        if (v is List) return [for (final e in v) mutate(e)];
        return v;
      }

      for (var i = 0; i < 400; i++) {
        final base = i.isEven ? proto2Snapshot() : legacySnapshot(running: true);
        final fuzzed = mutate(base);
        expect(() => MuSnapshot.parse(fuzzed), returnsNormally, reason: 'iteration $i');
        // And again against a previous snapshot (structural reuse path).
        final prev = MuSnapshot.parse(base);
        expect(() => MuSnapshot.parse(fuzzed, previous: prev), returnsNormally);
      }
    });
  });

  group('structural reuse', () {
    test('unchanged entries keep their instance, changed one is replaced', () {
      final m1 = proto2Snapshot();
      final s1 = MuSnapshot.parse(m1);
      final m2 = clone(m1);
      final entries = (m2['active_session'] as Map<String, dynamic>)['entries'] as List;
      (entries[1] as Map<String, dynamic>)['body'] = 'hi there, more';
      final s2 = MuSnapshot.parse(m2, previous: s1);
      final e1 = s1.active!.entries;
      final e2 = s2.active!.entries;
      expect(identical(e1[0], e2[0]), isTrue);
      expect(identical(e1[2], e2[2]), isTrue);
      expect(identical(e1[1], e2[1]), isFalse);
      expect((e2[1] as TurnEntry).body, 'hi there, more');
    });

    test('identical snapshot reuses the whole entries list and active session', () {
      final m = proto2Snapshot();
      final s1 = MuSnapshot.parse(m);
      final s2 = MuSnapshot.parse(clone(m), previous: s1);
      expect(identical(s1.active!.entries, s2.active!.entries), isTrue);
      expect(identical(s1.active, s2.active), isTrue);
      expect(identical(s1.sessions, s2.sessions), isTrue);
      expect(s1 == s2, isTrue);
    });

    test('entry equality and hash', () {
      const a = TurnEntry(id: 'x', body: 'b', tools: [ToolCall(verb: 'v', target: 't')]);
      const b = TurnEntry(id: 'x', body: 'b', tools: [ToolCall(verb: 'v', target: 't')]);
      expect(a == b, isTrue);
      expect(a.hashCode, b.hashCode);
      expect(a == const TurnEntry(id: 'x', body: 'c'), isFalse);
    });
  });

  group('reply and commands', () {
    test('reply parsing', () {
      expect(Reply.fromData({'ok': true}).ok, isTrue);
      final r = Reply.fromData({'ok': false, 'error': 'Unknown remote action: compact'});
      expect(r.isUnknownAction, isTrue);
      expect(r.isUnsupported, isTrue);
      expect(Reply.fromData('x').error, 'bad_reply');
      expect(Reply.fromData({'ok': false}).error, 'error');
      expect(Reply.fromData({'ok': false, 'error': 'bypass_needs_confirm'}).needsBypassConfirm, isTrue);
      expect(Reply.fromData({'ok': false, 'error': 'session_mismatch'}).isSessionMismatch, isTrue);
      expect(Reply.failure('timeout').isTimeout, isTrue);
      // `state` replies with the bare snapshot.
      final st = Reply.fromData(legacySnapshot());
      expect(st.ok, isTrue);
      expect(st.state, isNotNull);
      expect(Reply.fromData({'ok': true, 'state': legacySnapshot()}).state!['active_session_id'], 's1');
    });

    test('session_id on mutating commands, request_id on approve', () {
      expect(MuCommand.sendPrompt('x', sessionId: 's').params['session_id'], 's');
      expect(MuCommand.stop(sessionId: 's').params['session_id'], 's');
      expect(MuCommand.continueRun(sessionId: 's').params['session_id'], 's');
      expect(MuCommand.cancelWorker('w', sessionId: 's').params, {'session_id': 's', 'worker_id': 'w'});
      expect(MuCommand.answerQuestion(const [], sessionId: 's').params['session_id'], 's');
      expect(MuCommand.compact(sessionId: 's').params['session_id'], 's');
      expect(MuCommand.setPlanMode(true, sessionId: 's').params, {'session_id': 's', 'on': true});
      expect(MuCommand.setStageModel(1, 'm', 'high', sessionId: 's').params,
          {'session_id': 's', 'stage': 1, 'model_id': 'm', 'effort': 'high'});
      final ap = MuCommand.approve(requestId: 'r1', approved: true, sessionId: 's');
      expect(ap.params, {'session_id': 's', 'request_id': 'r1', 'approved': true});
      final bp = MuCommand.approve(requestId: 'r1', approved: true, sessionId: 's', bypass: true, bypassConfirmed: true);
      expect(bp.params['bypass'], true);
      expect(bp.params['bypass_confirmed'], true);
      // confirmation is never sent without bypass
      expect(MuCommand.approve(requestId: 'r', approved: true, sessionId: 's', bypassConfirmed: true).params.containsKey('bypass_confirmed'), isFalse);
    });

    test('other commands', () {
      expect(MuCommand.renameSession('s', '  hi ').params, {'session_id': 's', 'title': 'hi'});
      expect(MuCommand.pinSession('s', true).params, {'session_id': 's', 'pinned': true});
      expect(MuCommand.archiveSession('s', false).params, {'session_id': 's', 'archived': false});
      expect(MuCommand.workerOutput('w').params, {'worker_id': 'w'});
      expect(MuCommand.entriesBefore('e', limit: 500).params, {'id': 'e', 'limit': 40});
      expect(MuCommand.models().action, 'models');
      expect(MuCommand.setBypassOff().params, {'on': false});
      expect(MuCommand.selectSession('s').action, 'select_session');
      expect(MuCommand.newSession().action, 'new_session');
      expect(MuCommand.state().mutating, isFalse);
      expect(MuCommand.stop(sessionId: 's').mutating, isTrue);
      expect(MuCommand.uploadFile(name: 'a', mimeType: 'text/plain', base64Data: 'QQ==').params['name'], 'a');
    });
  });

  group('desktop fixtures (W1)', () {
    Map<String, dynamic>? load(String name) {
      final f = File('test/fixtures/$name');
      if (!f.existsSync()) return null;
      final d = jsonDecode(f.readAsStringSync());
      return d is Map<String, dynamic> ? d : null;
    }

    test('welcome', () {
      final w = load('welcome.json');
      if (w == null) return markTestSkipped('test/fixtures/welcome.json missing');
      final caps = Caps.parse(w);
      expect(caps.proto, 2);
      expect(caps.ctx && caps.replyErrors, isTrue);
    });

    test('approval snapshot: dangerous approval, attention, bypass', () {
      final m = load('snapshot_approval.json');
      if (m == null) return markTestSkipped('snapshot_approval.json missing');
      final s = MuSnapshot.parse(m);
      expect(s.active!.approval!.dangerous, isTrue);
      expect(s.active!.approval!.id, 'req-7f3a');
      expect(s.attention!.seq, 5);
      expect(s.attention!.kind, 'approval');
      expect(s.bypass, isTrue);
      expect(s.caps.attention, isTrue);
      expect(s.caps.bypass, isTrue);
    });

    test('question snapshot', () {
      final m = load('snapshot_question.json');
      if (m == null) return markTestSkipped('snapshot_question.json missing');
      final q = MuSnapshot.parse(m).active!.question!;
      expect(q.items.length, 2);
      expect(q.items[1].multiSelect, isTrue);
      expect(q.items[0].options, ['SQLite', 'Postgres']);
    });

    test('big snapshot parses and keeps instances on a repeat', () {
      final m = load('snapshot_big.json');
      if (m == null) return markTestSkipped('snapshot_big.json missing');
      final s1 = MuSnapshot.parse(m);
      final s2 = MuSnapshot.parse(m, previous: s1);
      expect(identical(s1.active!.entries, s2.active!.entries), isTrue);
      expect(s1.active!.entries.whereType<TurnEntry>().any((t) => t.bodyTruncated), isTrue);
    });

    test('every reply fixture is a well-formed Reply', () {
      final r = load('replies.json');
      if (r == null) return markTestSkipped('replies.json missing');
      // `state` is a placeholder string: that reply IS the bare snapshot (see snapshot_*.json).
      final bare = Reply.fromData(load('snapshot_idle.json') ?? legacySnapshot());
      expect(bare.ok, isTrue);
      expect(bare.state, isNotNull);
      for (final e in r.entries) {
        if (e.key == 'state') continue;
        expect(e.value, isA<Map>(), reason: e.key);
        final reply = Reply.fromData(e.value);
        expect((e.value as Map).containsKey('ok'), isTrue, reason: e.key);
        if (!reply.ok) expect(reply.error, isNotEmpty, reason: e.key);
      }
      expect(Reply.fromData(r['approve_bypass_needs_confirm']).needsBypassConfirm, isTrue);
      expect(Reply.fromData(r['unknown_action']).isUnknownAction, isTrue);
      expect(Reply.fromData(r['session_mismatch']).isSessionMismatch, isTrue);
      expect(Reply.fromData(r['approve_stale']).isStaleApproval, isTrue);
      expect(Reply.fromData(r['approve_bypass_ignored']).data['bypass_ignored'], isTrue);
      final sel = Reply.fromData(r['select_session_ok']);
      expect(sel.state, isNotNull);
      expect(MuSnapshot.parse(sel.state).active, isNotNull);
      final older = MuEntry.parseList(Reply.fromData(r['entries_before_ok']).data['entries']);
      expect(older.length, 2);
      expect(older.last, isA<TurnEntry>());
    });
  });

  group('fixtures', () {
    final dir = Directory('test/fixtures');
    final files = dir.existsSync()
        ? (dir.listSync().whereType<File>().where((f) => f.path.endsWith('.json')).toList()
          ..sort((a, b) => a.path.compareTo(b.path)))
        : <File>[];
    test('fixture files parse', () {
      if (files.isEmpty) {
        markTestSkipped('test/fixtures/*.json not present yet (generated by the desktop worker W1)');
        return;
      }
      for (final f in files) {
        final decoded = jsonDecode(f.readAsStringSync());
        Object? data = decoded;
        if (decoded is Map && decoded['type'] == 'snapshot' && decoded['data'] is Map) data = decoded['data'];
        if (decoded is Map && decoded['state'] is Map) data = decoded['state'];
        expect(() => MuSnapshot.parse(data), returnsNormally, reason: f.path);
        final s = MuSnapshot.parse(data);
        if (data is Map && data['proto'] != null) {
          expect(s.caps.proto, greaterThanOrEqualTo(2), reason: f.path);
        }
        if (data is Map && data['active_session'] is Map) {
          expect(s.active, isNotNull, reason: f.path);
          expect(s.active!.id, isNotEmpty, reason: f.path);
        }
      }
    });
  });
}
