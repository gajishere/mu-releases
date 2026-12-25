import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/protocol/protocol.dart';
import 'package:mu_mobile/ui/material.dart';
import 'package:mu_mobile/ui/squad_logic.dart';
import 'package:mu_mobile/ui/widgets/timeline.dart';

void paintAll(ActivityTimeline t, {ValueListenable<int>? now}) {
  for (final size in const [Size(320, 16), Size(0, 0), Size(1, 16), Size(400, 0)]) {
    final rec = ui.PictureRecorder();
    final canvas = Canvas(rec);
    AxisPainter(timeline: t, now: now).paint(canvas, Size(size.width, 22));
    for (var i = -1; i <= t.tracks.length; i++) {
      LanePainter(timeline: t, track: i, now: now).paint(canvas, size);
    }
    rec.endRecording().dispose();
  }
}

void main() {
  group('timeline painters never throw', () {
    test('empty timeline', () => paintAll(const ActivityTimeline()));

    test('odd data: end before start, null end, zero total, negative start, huge values', () {
      const t = ActivityTimeline(
        totalMs: 0,
        finished: false,
        tracks: [
          ActivityTrack(name: 'a', segs: [
            ActivitySeg(kind: 'tool', startMs: 500, endMs: 100),
            ActivitySeg(kind: 'thinking', startMs: -50, endMs: null),
            ActivitySeg(kind: '???', startMs: 1 << 40, endMs: 1 << 41),
            ActivitySeg(kind: 'queued', startMs: 0, endMs: 0),
            ActivitySeg(kind: 'error', startMs: 10, endMs: 12),
            ActivitySeg(kind: 'approval', startMs: 10, endMs: 30),
          ]),
          ActivityTrack(name: 'empty'),
        ],
        tools: [ActivityTool(track: 9, startMs: -5)],
      );
      paintAll(t);
      paintAll(t, now: ValueNotifier<int>(-100));
      paintAll(t, now: ValueNotifier<int>(1 << 30));
      paintAll(
        const ActivityTimeline(totalMs: -10, finished: true, tracks: [
          ActivityTrack(segs: [ActivitySeg(kind: 'tool', startMs: 5)]),
        ]),
      );
    });

    test('resolveSegs clamps and keeps order', () {
      final r = resolveSegs(
        const [
          ActivitySeg(kind: 'tool', startMs: 50, endMs: 10),
          ActivitySeg(kind: 'workers', startMs: 0),
          ActivitySeg(kind: 'x', startMs: 900, endMs: 950),
        ],
        totalMs: 100,
        nowMs: 80,
      );
      expect(r[0].start, 50);
      expect(r[0].end, 50);
      expect(r[1].end, 80);
      expect(r[1].open, isTrue);
      expect(r[1].cls, SegClass.workers);
      expect(r[2].start, 100);
      expect(r[2].end, 100);
    });

    test('span covers segments, tick step is sane', () {
      const t = ActivityTimeline(totalMs: 10, tracks: [
        ActivityTrack(segs: [ActivitySeg(kind: 'tool', startMs: 0, endMs: 9000)]),
      ]);
      expect(timelineSpan(t), 9000);
      expect(timelineSpan(t, liveMs: 20000), 20000);
      expect(niceTickStep(0, 300), 1000);
      expect(niceTickStep(60000, 300), greaterThanOrEqualTo(10000));
      expect(niceTickStep(1 << 40, 1), greaterThan(0));
    });
  });

  group('squad logic', () {
    test('workerStatus normalises', () {
      expect(workerStatus('Running'), 'running');
      expect(workerStatus('queued'), 'queued');
      expect(workerStatus('error'), 'failed');
      expect(workerStatus('Completed'), 'done');
      expect(workerStatus(''), 'done');
    });

    test('mergeSquad matches by role, then position; lists unmatched bubbles', () {
      const ws = [Worker(id: 'w1', role: 'Coder'), Worker(id: 'w2', role: 'Tester')];
      const bs = [
        DelegatedTurn(id: 'b1', role: 'Tester', wave: 1, idx: 1),
        DelegatedTurn(id: 'b0', role: 'Coder', wave: 1, idx: 0),
        DelegatedTurn(id: 'old', role: 'Reviewer', wave: 0, idx: 0),
      ];
      final m = mergeSquad(ws, bs);
      expect(m.map((e) => e.id), ['w1', 'w2', 'old']);
      expect(m[0].bubble!.id, 'b0');
      expect(m[1].bubble!.id, 'b1');
      expect(m[2].worker, isNull);
      expect(m.map((e) => e.number), [1, 2, 3]);
    });

    test('mergeSquad by position when roles are empty', () {
      const ws = [Worker(id: 'w1'), Worker(id: 'w2')];
      const bs = [DelegatedTurn(id: 'b0', idx: 0, wave: 1), DelegatedTurn(id: 'b1', idx: 1, wave: 1)];
      final m = mergeSquad(ws, bs);
      expect(m.map((e) => e.bubble?.id), ['b0', 'b1']);
    });

    test('workerLine texts', () {
      const tool = WorkerActivity(phase: 'tool', tool: 'Bash', arg: 'cargo test', toolStartedMs: 1000);
      final l = workerLine(tool, 43000);
      expect(l.label, 'Running command');
      expect(l.target, 'cargo test');
      expect(l.elapsedMs, 42000);
      expect(workerLine(const WorkerActivity(phase: 'model', phaseStartedMs: 1000), 13000).label, 'Waiting for model');
      expect(workerLine(const WorkerActivity(phase: 'starting'), 5).label, 'Starting');
      expect(workerLine(const WorkerActivity(phase: 'approval'), 5).label, 'Waiting for approval');
    });

    test('counters and split', () {
      expect(workerCounters(elapsedMs: 984000, steps: 35, tokens: 305500), '16m 24s  ·  35 steps  ·  305.5k tok');
      expect(workerCounters(elapsedMs: 0, steps: 1, tokens: 0), '1 step');
      const a = WorkerActivity(modelMs: 660000, toolMs: 300000);
      expect(workerSplit(a, 0, live: false), 'model 11m 00s  ·  commands & tools 5m 00s');
      expect(workerSplit(const WorkerActivity(), 0, live: false), '');
    });

    test('effort normalisation and lane status', () {
      expect(normalizeEffort('Med'), 'medium');
      expect(normalizeEffort('High'), 'high');
      expect(effortLabel('xhigh'), 'XHigh');
      expect(laneStatus('failed', finished: false), 'Failed');
      expect(laneStatus('running', finished: true), 'Stopped');
      expect(laneStatus('', finished: true), 'Done');
      expect(trackDurationMs(const ActivityTrack(segs: [ActivitySeg(startMs: 10, endMs: 70)]), 0), 60);
    });
  });
}
