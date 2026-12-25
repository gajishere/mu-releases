import 'dart:math' as math;

import 'package:flutter/foundation.dart';

import '../../protocol/protocol.dart';
import '../format.dart';
import '../material.dart';
import '../squad_logic.dart';
import '../theme.dart';
import 'live_clock.dart';
import 'pressable.dart';
import 'provider_mark.dart';

/// The desktop's timeline colours (`activity_card.rs`): model violet, tools blue, waiting on workers ink, approval
/// amber, error rose, queued outlined. Never the provider colours.
Color segColor(SegClass c) => switch (c) {
      SegClass.model => MuColors.think,
      SegClass.tool => MuColors.link,
      SegClass.workers => MuColors.ink1,
      SegClass.approval => MuColors.ask,
      SegClass.error => MuColors.danger,
      SegClass.queued => MuColors.ink2,
    };

String segLabel(SegClass c) => switch (c) {
      SegClass.model => 'Model',
      SegClass.tool => 'Tools',
      SegClass.workers => 'Workers',
      SegClass.approval => 'Approval',
      SegClass.error => 'Error',
      SegClass.queued => 'Queued',
    };

const double kLaneBarHeight = 16;
const double kAxisHeight = 22;
const double _kInset = MuSpace.x3;
const double _kAxisFont = 10.5;

/// Paints one lane: a track bar with its coloured segments and the live playhead. Safe for any data
/// (end before start, open ends, a zero total): it clamps instead of throwing. Repaints only when the run
/// clock ticks (about once a second), not on a frame timer.
class LanePainter extends CustomPainter {
  final bool light = MuColors.isLight;
  LanePainter({
    required this.timeline,
    required this.track,
    this.now,
  }) : super(repaint: now);

  final ActivityTimeline timeline;
  final int track;

  /// Live run clock in ms (null: static).
  final ValueListenable<int>? now;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 0 || size.height <= 0 || track < 0 || track >= timeline.tracks.length) return;
    final live = timeline.finished ? null : now?.value;
    final span = math.max(1, timelineSpan(timeline, liveMs: live));
    final nowMs = live == null ? timeline.totalMs : math.max(live, timeline.totalMs);
    final w = size.width, h = size.height;
    final radius = Radius.circular(math.min(4, h / 2));
    final bar = RRect.fromRectAndRadius(Rect.fromLTWH(0, 0, w, h), radius);
    canvas.drawRRect(bar, Paint()..color = MuColors.bg2);
    canvas.save();
    canvas.clipRRect(bar);
    final segs = resolveTrackSegs(timeline, track, totalMs: span, nowMs: nowMs);
    for (final s in segs) {
      final x0 = w * (s.start / span);
      var x1 = w * (s.end / span);
      if (x1 - x0 < 2) x1 = x0 + 2;
      if (x1 > w) {
        x1 = w;
      }
      final r = Rect.fromLTRB(math.min(x0, w - 2), 1, x1, h - 1);
      final color = segColor(s.cls);
      switch (s.cls) {
        case SegClass.queued:
          canvas.drawRRect(
            RRect.fromRectAndRadius(r.deflate(0.5), const Radius.circular(3)),
            Paint()
              ..style = PaintingStyle.stroke
              ..strokeWidth = 1
              ..color = color.withValues(alpha: 0.7),
          );
        case SegClass.error:
          canvas.save();
          canvas.clipRRect(RRect.fromRectAndRadius(r, const Radius.circular(3)));
          canvas.drawRect(r, Paint()..color = MuColors.dangerSoft);
          final line = Paint()
            ..color = color
            ..strokeWidth = 1.6;
          for (var x = r.left - h; x < r.right; x += 5) {
            canvas.drawLine(Offset(x, r.bottom), Offset(x + h, r.top), line);
          }
          canvas.restore();
        default:
          canvas.drawRRect(RRect.fromRectAndRadius(r, const Radius.circular(3)), Paint()..color = color);
      }
    }
    canvas.restore();
    if (live != null) {
      final x = (w * (nowMs / span)).clamp(0.0, math.max(0.0, w - 1)).toDouble();
      canvas.drawRect(Rect.fromLTWH(x - 0.75, -2, 1.5, h + 4), Paint()..color = MuColors.ink1);
    }
  }

  @override
  bool shouldRepaint(LanePainter old) => old.light != light || old.track != track || old.now != now || old.timeline != timeline;
}

/// Paints the shared time axis (ticks + m:ss labels). Labels follow the system text scale; ticks are thinned
/// out so two labels never touch.
class AxisPainter extends CustomPainter {
  final bool light = MuColors.isLight;
  AxisPainter({
    required this.timeline,
    this.now,
    this.base = const TextStyle(),
    this.textScaler = TextScaler.noScaling,
  }) : super(repaint: now);

  /// Inherited text style (family): a painter has no widget context, so the caller passes it in.
  final TextStyle base;
  final TextScaler textScaler;

  final ActivityTimeline timeline;
  final ValueListenable<int>? now;

  TextPainter _label(String text) => TextPainter(
        text: TextSpan(
          text: text,
          style: base.merge(MuText.tabular).copyWith(fontSize: _kAxisFont, color: MuColors.ink3),
        ),
        textDirection: TextDirection.ltr,
        textScaler: textScaler,
        maxLines: 1,
      )..layout();

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 0 || size.height <= 0) return;
    final live = timeline.finished ? null : now?.value;
    final span = math.max(1, timelineSpan(timeline, liveMs: live));
    // The widest label is the last one; leave a gap of 12 px around it.
    final widest = _label(fmtClock(span)).width;
    final step = niceTickStep(span, size.width, minPx: math.max(56, widest + 12));
    final tick = Paint()
      ..color = MuColors.lineStrong
      ..strokeWidth = 1;
    const maxTicks = 40;
    var n = 0;
    for (var t = 0; t <= span && n < maxTicks; t += step, n++) {
      final x = size.width * (t / span);
      canvas.drawLine(Offset(x, size.height - 5), Offset(x, size.height), tick);
      final tp = _label(fmtClock(t));
      final dx = (x - tp.width / 2).clamp(0.0, math.max(0.0, size.width - tp.width)).toDouble();
      tp.paint(canvas, Offset(dx, 0));
    }
  }

  @override
  bool shouldRepaint(AxisPainter old) =>
      old.light != light || old.timeline != timeline || old.now != now || old.base != base || old.textScaler != textScaler;
}

/// The lanes of the activity timeline on one shared time axis (lead + workers), a legend, and the split of the
/// selected lane. Lanes are drawn with [CustomPaint] that repaints only for the live clock, never by
/// rebuilding widgets.
class TimelineView extends StatefulWidget {
  const TimelineView({super.key, required this.timeline, this.liveMs});

  final ActivityTimeline timeline;

  /// Run clock in ms while the run is live (drives the playhead and open segments). Without it the
  /// timeline is drawn as of its last snapshot.
  final ValueListenable<int>? liveMs;

  @override
  State<TimelineView> createState() => _TimelineViewState();
}

class _TimelineViewState extends State<TimelineView> {
  int? _selected = 0;

  /// The kinds present on any lane (as drawn, after the workers-wait mapping), in legend order.
  static Set<SegClass> kindsOf(ActivityTimeline t) {
    final span = math.max(1, timelineSpan(t));
    return {
      for (var i = 0; i < t.tracks.length; i++)
        for (final s in resolveTrackSegs(t, i, totalMs: span, nowMs: span)) s.cls,
      for (final tr in t.tracks) ...[
        if (tr.modelMs > 0) SegClass.model,
        if (tr.toolMs > 0) SegClass.tool,
        if (tr.workersMs > 0) SegClass.workers,
      ],
    };
  }

  @override
  Widget build(BuildContext context) {
    final t = widget.timeline;
    final scaler = MediaQuery.textScalerOf(context);
    final kinds = kindsOf(t);
    final sel = _selected != null && _selected! < t.tracks.length ? _selected : null;
    final axisH = math.max(kAxisHeight, scaler.scale(_kAxisFont) * 1.3 + 10);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (kinds.isNotEmpty)
          Padding(
            padding: const EdgeInsets.only(bottom: MuSpace.x3),
            child: Wrap(
              spacing: MuSpace.x3,
              runSpacing: 4,
              children: [
                for (final k in SegClass.values)
                  if (kinds.contains(k)) _LegendDot(k),
              ],
            ),
          ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: _kInset),
          child: SizedBox(
            height: axisH,
            width: double.infinity,
            child: CustomPaint(
              painter: AxisPainter(timeline: t, now: widget.liveMs, base: DefaultTextStyle.of(context).style, textScaler: scaler),
            ),
          ),
        ),
        for (var i = 0; i < t.tracks.length; i++) ...[
          _Lane(
            key: ValueKey('lane-$i'),
            timeline: t,
            index: i,
            selected: sel == i,
            now: widget.liveMs,
            onTap: () => setState(() => _selected = sel == i ? null : i),
          ),
          if (sel == i) _SplitCard(track: t.tracks[i]) else const SizedBox(height: MuSpace.x1),
        ],
      ],
    );
  }
}

class _LegendDot extends StatelessWidget {
  const _LegendDot(this.k);
  final SegClass k;

  @override
  Widget build(BuildContext context) {
    final c = segColor(k);
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Container(
          width: 9,
          height: 9,
          decoration: BoxDecoration(
            color: k == SegClass.queued ? Colors.transparent : c,
            border: k == SegClass.queued ? Border.all(color: c) : null,
            borderRadius: BorderRadius.circular(2.5),
          ),
        ),
        const SizedBox(width: 5),
        Text(segLabel(k), style: MuText.caption),
      ],
    );
  }
}

class _Lane extends StatelessWidget {
  const _Lane({
    super.key,
    required this.timeline,
    required this.index,
    required this.selected,
    required this.now,
    required this.onTap,
  });

  final ActivityTimeline timeline;
  final int index;
  final bool selected;
  final ValueListenable<int>? now;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final t = timeline.tracks[index];
    final status = laneStatus(t.outcome, finished: timeline.finished);
    final active = !timeline.finished && status == 'Running';
    final statusColor = switch (status) {
      'Failed' => MuColors.danger,
      'Running' => MuColors.signal,
      'Queued' => MuColors.warn,
      _ => MuColors.ink3,
    };
    final title = t.name.isEmpty ? (t.role.isEmpty ? 'Lane ${index + 1}' : t.role) : t.name;
    Widget header(int nowMs) {
      final dur = fmtDuration(trackDurationMs(t, nowMs));
      return LayoutBuilder(
        builder: (context, c) => Row(
          children: [
            ProviderMark(provider: t.provider, model: t.model, size: 14),
            const SizedBox(width: MuSpace.x2),
            Expanded(child: Text(title, style: MuText.label, maxLines: 1, overflow: TextOverflow.ellipsis)),
            const SizedBox(width: MuSpace.x2),
            if (active)
              Padding(padding: const EdgeInsets.only(right: 6), child: PulseDot(color: MuColors.signal, size: 6)),
            ConstrainedBox(
              constraints: BoxConstraints(maxWidth: c.maxWidth * 0.62),
              child: Text.rich(
                TextSpan(
                  children: [
                    TextSpan(text: status, style: MuText.caption.copyWith(color: statusColor, fontWeight: FontWeight.w500)),
                    TextSpan(text: '  ·  $dur', style: MuText.tabular),
                  ],
                ),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            AnimatedRotation(
              turns: selected ? 0.25 : 0,
              duration: MuMotion.d(context, MuMotion.base),
              curve: MuMotion.out,
              child: Icon(Icons.chevron_right_rounded, size: 20, color: MuColors.ink3),
            ),
          ],
        ),
      );
    }

    final nowMs = timeline.totalMs;
    final split = trackSplitText(t);
    final line = BorderSide(color: MuColors.lineStrong);
    return Pressable(
      radius: MuRadius.sm,
      minSize: const Size(48, 52),
      selected: selected,
      semanticLabel: '$title, $status, ${fmtDuration(trackDurationMs(t, nowMs))}.'
          '${split.isEmpty ? '' : ' $split.'} ${selected ? 'Hide' : 'Show'} time split.',
      onTap: onTap,
      child: Container(
        width: double.infinity,
        padding: const EdgeInsets.symmetric(horizontal: _kInset, vertical: MuSpace.x2),
        decoration: BoxDecoration(
          color: selected ? MuColors.bg1 : Colors.transparent,
          // Selected: shares its border with the split card below (no bottom edge).
          border: selected ? Border(top: line, left: line, right: line) : null,
          borderRadius: selected
              ? const BorderRadius.vertical(top: Radius.circular(MuRadius.sm))
              : BorderRadius.circular(MuRadius.sm),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (active && now != null)
              ValueListenableBuilder<int>(valueListenable: now!, builder: (_, v, __) => header(v))
            else
              header(nowMs),
            const SizedBox(height: 6),
            SizedBox(
              height: kLaneBarHeight,
              child: CustomPaint(painter: LanePainter(timeline: timeline, track: index, now: now)),
            ),
          ],
        ),
      ),
    );
  }
}

/// Model / tools / workers split of one lane: proportion bar plus figures (the colours are explained by the
/// legend above the lanes, so there is no second legend here).
class _SplitCard extends StatelessWidget {
  const _SplitCard({required this.track});
  final ActivityTrack track;

  @override
  Widget build(BuildContext context) {
    final parts = [
      (SegClass.model, track.modelMs, 'Model'),
      (SegClass.tool, track.toolMs, 'Tools'),
      (SegClass.workers, track.workersMs, 'Workers'),
    ];
    final total = parts.fold<int>(0, (a, p) => a + (p.$2 < 0 ? 0 : p.$2));
    final line = BorderSide(color: MuColors.lineStrong);
    return Container(
      margin: const EdgeInsets.only(bottom: MuSpace.x2),
      padding: const EdgeInsets.all(_kInset),
      decoration: BoxDecoration(
        color: MuColors.bg1,
        border: Border(left: line, right: line, bottom: line),
        borderRadius: const BorderRadius.vertical(bottom: Radius.circular(MuRadius.sm)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (track.model.isNotEmpty) Text(track.model, style: MuText.caption),
          if (total <= 0)
            Text('No time split reported yet.', style: MuText.bodySmall)
          else ...[
            const SizedBox(height: MuSpace.x2),
            ExcludeSemantics(
              child: ClipRRect(
                borderRadius: BorderRadius.circular(3),
                child: SizedBox(
                  height: 8,
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      for (final p in parts)
                        if (p.$2 > 0) Expanded(flex: p.$2, child: ColoredBox(color: segColor(p.$1))),
                    ],
                  ),
                ),
              ),
            ),
            const SizedBox(height: MuSpace.x3),
            Wrap(
              spacing: MuSpace.x4,
              runSpacing: MuSpace.x2,
              children: [
                for (final p in parts)
                  if (p.$2 > 0)
                    Text.rich(
                      TextSpan(
                        children: [
                          TextSpan(text: '${p.$3} ', style: MuText.caption),
                          TextSpan(text: fmtSplit(p.$2), style: MuText.tabular.copyWith(color: MuColors.ink1)),
                        ],
                      ),
                    ),
              ],
            ),
          ],
        ],
      ),
    );
  }
}
