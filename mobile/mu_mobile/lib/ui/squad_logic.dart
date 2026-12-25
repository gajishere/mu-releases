/// Pure helpers for the Squad / Activity / Limits screens (no widgets, unit-testable).
library;

import '../protocol/protocol.dart';
import 'format.dart';

/// Normalised worker status: `queued|running|done|failed|stopped`. `stopped` is a worker the user cancelled:
/// that is not a failure.
String workerStatus(String raw) {
  final s = raw.toLowerCase();
  if (s.contains('queue') || s == 'pending' || s == 'waiting') return 'queued';
  if (s == 'cancelled' || s == 'canceled' || s == 'stopped') return 'stopped';
  if (s.contains('fail') || s.contains('error')) return 'failed';
  if (s == 'running' || s == 'active' || s == 'in_progress' || s == 'working' || s == 'starting') return 'running';
  return 'done';
}

bool workerLive(String status) => status == 'queued' || status == 'running';

/// A running worker that waits for the user to approve one of its commands.
bool workerWaitsForApproval(String status, WorkerActivity? a) => status == 'running' && a?.phase == 'approval';

/// Effective status of a squad row: the worker row, else the state of its delegated bubble.
String squadStatus(SquadItem it) {
  final w = it.worker;
  if (w != null) return workerStatus(w.status);
  final b = it.bubble;
  if (b == null) return 'done';
  return b.hasError ? 'failed' : (b.streaming ? 'running' : 'done');
}

/// Scan order of the Workers screen: failed and approval-waiting first, then running, queued, finished.
int squadRank(SquadItem it) {
  final status = squadStatus(it);
  if (status == 'failed') return 0;
  if (workerWaitsForApproval(status, it.worker?.activity)) return 1;
  return switch (status) { 'running' => 2, 'queued' => 3, _ => 4 };
}

/// Items sorted by [squadRank]; the original order is kept inside a rank (a stable sort), and every item keeps
/// its own "#n".
List<SquadItem> sortSquad(List<SquadItem> items) {
  final indexed = [for (var i = 0; i < items.length; i++) (i, items[i])];
  indexed.sort((a, b) {
    final c = squadRank(a.$2).compareTo(squadRank(b.$2));
    return c != 0 ? c : a.$1.compareTo(b.$1);
  });
  return [for (final e in indexed) e.$2];
}

/// "6 workers · 1 failed · 2 running" (parts at zero are left out); null without workers.
String? squadSubtitle(List<SquadItem> items) {
  if (items.isEmpty) return null;
  var failed = 0, running = 0;
  for (final it in items) {
    switch (squadStatus(it)) {
      case 'failed':
        failed++;
      case 'running':
        running++;
    }
  }
  return [
    '${items.length} ${items.length == 1 ? 'worker' : 'workers'}',
    if (failed > 0) '$failed failed',
    if (running > 0) '$running running',
  ].join('  ·  ');
}

/// Number of workers whose last state is a failure (not a stop the user asked for).
int failedWorkers(List<Worker> ws) => ws.where((w) => workerStatus(w.status) == 'failed').length;

/// Lower-case letters and digits only, for "is this the same sentence" comparisons.
String _flat(String s) => s.toLowerCase().replaceAll(RegExp(r'[^a-z0-9]'), '');

/// Whether [a] and [b] say the same thing (ignoring case, punctuation and a trailing ellipsis).
bool sameText(String a, String b) {
  final x = _flat(a), y = _flat(b);
  return x.isNotEmpty && x == y;
}

/// One Squad row: a worker, its delegated bubble, or both.
class SquadItem {
  const SquadItem({this.worker, this.bubble, required this.number});
  final Worker? worker;
  final DelegatedTurn? bubble;

  /// 1-based position in the list (the "#n" of the role).
  final int number;

  /// Stable key: the worker row id, else the bubble id.
  String get id => worker?.id ?? bubble?.id ?? '';
  String get role => (worker?.role.isNotEmpty ?? false) ? worker!.role : (bubble?.role ?? '');
}

/// Pairs each worker row with its delegated bubble. A bubble matches the first unmatched worker with the same
/// role (bubbles ordered oldest wave first, then idx); workers left over take the bubble at their own position
/// when it is unmatched and has no competing role. Bubbles that match nothing are listed after the workers.
List<SquadItem> mergeSquad(List<Worker> workers, List<DelegatedTurn> bubbles) {
  final sorted = [...bubbles]..sort((a, b) => a.wave != b.wave ? a.wave.compareTo(b.wave) : a.idx.compareTo(b.idx));
  final used = <int>{};
  final match = List<int?>.filled(workers.length, null);
  for (var i = 0; i < workers.length; i++) {
    final role = workers[i].role.toLowerCase();
    if (role.isEmpty) continue;
    for (var j = 0; j < sorted.length; j++) {
      if (!used.contains(j) && sorted[j].role.toLowerCase() == role) {
        match[i] = j;
        used.add(j);
        break;
      }
    }
  }
  for (var i = 0; i < workers.length; i++) {
    if (match[i] != null) continue;
    // Same position, only when the role gives no contradicting hint.
    final j = sorted.length - workers.length + i;
    if (j >= 0 && j < sorted.length && !used.contains(j)) {
      final br = sorted[j].role.toLowerCase(), wr = workers[i].role.toLowerCase();
      if (br.isEmpty || wr.isEmpty) {
        match[i] = j;
        used.add(j);
      }
    }
  }
  final out = <SquadItem>[];
  for (var i = 0; i < workers.length; i++) {
    out.add(SquadItem(worker: workers[i], bubble: match[i] == null ? null : sorted[match[i]!], number: out.length + 1));
  }
  // Unmatched bubbles, newest wave first (as the desktop sends them).
  for (var j = sorted.length - 1; j >= 0; j--) {
    if (!used.contains(j)) out.add(SquadItem(bubble: sorted[j], number: out.length + 1));
  }
  return out;
}

/// The stage (model chain node) a worker role most likely runs on, for the effort / sandbox hint.
StageNode? stageFor(String role, List<StageNode> nodes) {
  final r = role.toLowerCase();
  if (r.isNotEmpty) {
    for (final n in nodes) {
      if (n.role.toLowerCase() == r) return n;
    }
  }
  for (final n in nodes) {
    if (n.trigger.toLowerCase().contains('delegate')) return n;
  }
  return null;
}

/// "Running command" style label for a tool verb.
String toolPhrase(String verb) {
  switch (verb.toLowerCase()) {
    case 'bash' || 'shell' || 'run' || 'exec' || 'command':
      return 'Running command';
    case 'read':
      return 'Reading';
    case 'edit' || 'write' || 'patch' || 'apply_patch' || 'multiedit':
      return 'Editing';
    case 'grep' || 'glob' || 'search' || 'find' || 'ls':
      return 'Searching';
    case 'workers':
      return 'Waiting for workers';
    case '':
      return 'Running a tool';
    default:
      return verb;
  }
}

/// Live status line of a running worker from its `activity` ("Running command: cargo test", "Waiting for model").
/// [elapsedMs] is the time spent in the current phase (null when unknown).
({String label, String? target, int? elapsedMs}) workerLine(WorkerActivity a, int nowMs) {
  int? since(int started) => started <= 0 ? null : (nowMs - started < 0 ? 0 : nowMs - started);
  switch (a.phase) {
    case 'tool':
      return (
        label: toolPhrase(a.tool),
        target: a.arg.isEmpty ? null : a.arg,
        elapsedMs: since(a.toolStartedMs > 0 ? a.toolStartedMs : a.phaseStartedMs),
      );
    case 'model':
      return (label: 'Waiting for model', target: null, elapsedMs: since(a.phaseStartedMs));
    case 'approval':
      return (label: 'Waiting for approval', target: null, elapsedMs: since(a.phaseStartedMs));
    case 'starting':
      return (label: 'Starting', target: null, elapsedMs: null);
    case 'idle':
      return (label: 'Idle', target: null, elapsedMs: since(a.phaseStartedMs));
    default:
      return (label: 'Working', target: null, elapsedMs: null);
  }
}

/// "16m 24s" / "42s" / "1h 02m" for a duration (coarser than [fmtSplit]).
String fmtDuration(int ms) {
  final s = (ms < 0 ? 0 : ms) ~/ 1000;
  if (s < 60) return '${s}s';
  final m = s ~/ 60;
  if (m < 60) return '${m}m ${(s % 60).toString().padLeft(2, '0')}s';
  return '${m ~/ 60}h ${(m % 60).toString().padLeft(2, '0')}m';
}

/// "16m 24s · 35 steps · 305.5k tok" (parts without data are left out).
String workerCounters({required int elapsedMs, required int steps, required int tokens}) => [
      if (elapsedMs > 0) fmtDuration(elapsedMs),
      if (steps > 0) '$steps ${steps == 1 ? 'step' : 'steps'}',
      if (tokens > 0) '${_tok(tokens)} tok',
    ].join('  ·  ');

/// "305.5k" / "1.2M": one decimal from 1000 up (fmtTokens drops it above 100k).
String _tok(int n) {
  if (n >= 1000000) return '${(n / 1000000).toStringAsFixed(1)}M';
  if (n >= 1000) return '${(n / 1000).toStringAsFixed(1)}k';
  return '$n';
}

/// "model 11m · commands & tools 5m" with the open phase counted up to [nowMs].
String workerSplit(WorkerActivity a, int nowMs, {required bool live}) {
  var model = a.modelMs, tool = a.toolMs;
  if (live && a.phaseStartedMs > 0) {
    final open = nowMs - a.phaseStartedMs;
    if (open > 0) {
      if (a.phase == 'model') model += open;
      if (a.phase == 'tool') tool += open;
    }
  }
  if (model <= 0 && tool <= 0) return '';
  return 'model ${_coarse(model)}  ·  commands & tools ${_coarse(tool)}';
}

String _coarse(int ms) {
  final s = (ms < 0 ? 0 : ms) ~/ 1000;
  if (s < 60) return fmtSplit(ms);
  return fmtDuration(ms);
}

// ---------------------------------------------------------------------------
// activity timeline
// ---------------------------------------------------------------------------

/// Visual class of a timeline segment kind.
enum SegClass { model, tool, workers, approval, error, queued }

SegClass segClass(String kind) {
  final k = kind.toLowerCase();
  if (k.contains('tool')) return SegClass.tool;
  if (k.contains('worker')) return SegClass.workers;
  if (k.contains('approv')) return SegClass.approval;
  if (k.contains('err') || k.contains('fail')) return SegClass.error;
  if (k.contains('queue') || k.contains('wait')) return SegClass.queued;
  return SegClass.model; // thinking | working | model | unknown
}

/// A segment clamped into `[0, total]` with `end >= start`.
class ResolvedSeg {
  const ResolvedSeg(this.cls, this.start, this.end, this.open);
  final SegClass cls;
  final int start, end;
  final bool open;
}

/// Resolves raw segments against [nowMs] (the run clock): open segments end at [nowMs], an end before the start
/// collapses to a point, and everything is clamped to `[0, totalMs]`. Never throws, whatever the input.
List<ResolvedSeg> resolveSegs(List<ActivitySeg> segs, {required int totalMs, required int nowMs}) {
  final total = totalMs < 0 ? 0 : totalMs;
  final out = <ResolvedSeg>[];
  for (final s in segs) {
    final start = s.startMs < 0 ? 0 : s.startMs;
    final open = s.endMs == null;
    var end = s.endMs ?? nowMs;
    if (end < start) end = start;
    out.add(ResolvedSeg(segClass(s.kind), start > total ? total : start, end > total ? total : end, open));
  }
  return out;
}

/// Segments of one lane, with the time the lane waited on its workers coloured as [SegClass.workers]: the
/// desktop records that wait as a `tool` segment plus a `Workers` tool entry on the same track, so the part of
/// a tool segment covered by such an entry is reclassified.
List<ResolvedSeg> resolveTrackSegs(ActivityTimeline t, int track, {required int totalMs, required int nowMs}) {
  if (track < 0 || track >= t.tracks.length) return const [];
  final base = resolveSegs(t.tracks[track].segs, totalMs: totalMs, nowMs: nowMs);
  final waits = <(int, int)>[
    for (final tool in t.tools)
      if (tool.track == track && tool.verb.toLowerCase() == 'workers')
        (tool.startMs < 0 ? 0 : tool.startMs, (tool.endMs ?? nowMs) < tool.startMs ? tool.startMs : (tool.endMs ?? nowMs)),
  ];
  if (waits.isEmpty) return base;
  waits.sort((a, b) => a.$1.compareTo(b.$1));
  final out = <ResolvedSeg>[];
  for (final s in base) {
    if (s.cls != SegClass.tool) {
      out.add(s);
      continue;
    }
    var cursor = s.start;
    for (final w in waits) {
      final lo = w.$1 > cursor ? w.$1 : cursor;
      final hi = w.$2 < s.end ? w.$2 : s.end;
      if (hi <= lo) continue;
      if (lo > cursor) out.add(ResolvedSeg(SegClass.tool, cursor, lo, false));
      out.add(ResolvedSeg(SegClass.workers, lo, hi, s.open && hi == s.end));
      cursor = hi;
    }
    if (cursor < s.end || cursor == s.start) out.add(ResolvedSeg(SegClass.tool, cursor, s.end, s.open));
  }
  return out;
}

/// "Model 2.8s, Tools 0.4s, Workers 3.8s" for screen readers (parts at zero are left out).
String trackSplitText(ActivityTrack t) {
  final parts = [
    if (t.modelMs > 0) 'Model ${fmtSplit(t.modelMs)}',
    if (t.toolMs > 0) 'Tools ${fmtSplit(t.toolMs)}',
    if (t.workersMs > 0) 'Workers ${fmtSplit(t.workersMs)}',
  ];
  return parts.join(', ');
}

/// The run length to draw: the largest of the reported total and any segment end (so odd data never overflows).
int timelineSpan(ActivityTimeline t, {int? liveMs}) {
  var span = liveMs ?? t.totalMs;
  if (span < t.totalMs) span = t.totalMs;
  for (final tr in t.tracks) {
    for (final s in tr.segs) {
      final e = s.endMs ?? 0;
      if (e > span) span = e;
      if (s.startMs > span) span = s.startMs;
    }
  }
  return span < 0 ? 0 : span;
}

/// A "nice" tick step (ms) so that ticks are at least [minPx] apart on [widthPx] for a span of [spanMs].
int niceTickStep(int spanMs, double widthPx, {double minPx = 56}) {
  if (spanMs <= 0 || widthPx <= 0) return 1000;
  const steps = [
    250, 500, 1000, 2000, 5000, 10000, 15000, 30000, 60000, 120000, 300000, 600000, 900000, 1800000, 3600000,
    7200000, 21600000,
  ];
  final msPerPx = spanMs / widthPx;
  for (final s in steps) {
    if (s / msPerPx >= minPx) return s;
  }
  return steps.last;
}

String laneStatus(String outcome, {required bool finished}) {
  final o = outcome.toLowerCase();
  if (o.contains('fail') || o.contains('error')) return 'Failed';
  if (o == 'running' || o == 'active' || o == 'working') return finished ? 'Stopped' : 'Running';
  if (o == 'queued' || o == 'pending') return 'Queued';
  if (o.isEmpty) return finished ? 'Done' : 'Running';
  return 'Done';
}

/// Duration of a track: first segment start to last segment end (open ones run to [nowMs]).
int trackDurationMs(ActivityTrack t, int nowMs) {
  if (t.segs.isEmpty) return 0;
  var lo = 1 << 40, hi = 0;
  for (final s in t.segs) {
    final st = s.startMs < 0 ? 0 : s.startMs;
    final en = s.endMs ?? nowMs;
    if (st < lo) lo = st;
    if (en > hi) hi = en;
  }
  return hi > lo ? hi - lo : 0;
}

// ---------------------------------------------------------------------------
// limits
// ---------------------------------------------------------------------------

/// Thresholds shared by every usage / context gauge (Usage bars, the chat context chip).
const double kUsageWarnPct = 65, kUsageHotPct = 85;

enum UsageLevel { calm, warn, hot }

/// Level of a usage percentage: calm below 65 %, warn from 65 %, hot (over the limit) from 85 %.
UsageLevel usageLevel(double pct) =>
    pct >= kUsageHotPct ? UsageLevel.hot : (pct >= kUsageWarnPct ? UsageLevel.warn : UsageLevel.calm);

/// Effort as the catalog spells it (`low|medium|high|xhigh|max`) from a node label such as "Med" / "High".
String normalizeEffort(String label) {
  final e = label.trim().toLowerCase();
  return switch (e) {
    'med' || 'medium' => 'medium',
    'xhigh' || 'x-high' || 'extra high' => 'xhigh',
    _ => e,
  };
}

/// Pretty effort word for a catalog value.
String effortLabel(String e) => switch (e) {
      'medium' => 'Med',
      'xhigh' => 'XHigh',
      '' => '',
      _ => e[0].toUpperCase() + e.substring(1),
    };
