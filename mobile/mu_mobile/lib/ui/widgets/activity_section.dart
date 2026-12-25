import 'dart:async';

import 'package:flutter/foundation.dart';

import '../../protocol/protocol.dart';
import '../../state/session_store.dart';
import '../core_scope.dart';
import '../format.dart';
import '../material.dart';
import '../squad_logic.dart';
import '../theme.dart';
import 'common.dart';
import 'live_clock.dart';
import '../ui_clock.dart';
import 'tab_gate.dart';
import 'timeline.dart';

/// The timeline of the current run, below the workers: one lane per track on a shared time axis with a live playhead,
/// then the tool list (newest first, collapsed to 8). Empty when there is no run to show.
class ActivitySection extends StatefulWidget {
  const ActivitySection({super.key});

  @override
  State<ActivitySection> createState() => _ActivitySectionState();
}

class _ActivitySectionState extends State<ActivitySection> {
  static const int _collapsed = 8;

  late SessionStore _store;
  late UiClock _clock;
  bool _init = false;
  Timer? _timer;
  final ValueNotifier<int> _liveMs = ValueNotifier<int>(0);
  int _anchorLocal = 0;
  int _baseMs = 0;
  bool _showAll = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_init) return;
    _init = true;
    _store = CoreScope.of(context).store;
    _clock = UiClock.of(context);
    _store.activity.addListener(_onActivity);
    _onActivity();
    // The playhead and the elapsed clock tick once a second (never per frame).
    _timer = Timer.periodic(const Duration(seconds: 1), (_) => _tick());
  }

  /// New snapshot: re-anchor the run clock to the desktop's.
  void _onActivity() {
    final t = _store.activity.value;
    _baseMs = t?.totalMs ?? 0;
    _anchorLocal = _clock.now();
    _liveMs.value = _baseMs;
  }

  void _tick() {
    final t = _store.activity.value;
    if (!mounted || t == null || t.finished || !TickerMode.valuesOf(context).enabled) return;
    // Frozen while offline: the clock does not advance, so neither does the run time.
    final v = _baseMs + (_clock.now() - _anchorLocal).clamp(0, 1 << 40);
    if (v != _liveMs.value) _liveMs.value = v;
  }

  @override
  void dispose() {
    _timer?.cancel();
    if (_init) _store.activity.removeListener(_onActivity);
    _liveMs.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final store = _store;
    return GatedBuilder(
      listenable: Listenable.merge([store.activity, store.caps, _clock]),
      builder: (context) {
        final t = store.activity.value;
        if (t == null || t.tracks.isEmpty) return const SizedBox.shrink();
        return _Body(
          timeline: t,
          paused: _clock.paused,
          liveMs: _liveMs,
          showAll: _showAll,
          collapsed: _collapsed,
          onToggleAll: () => setState(() => _showAll = !_showAll),
        );
      },
    );
  }
}

class _Body extends StatelessWidget {
  const _Body({
    required this.timeline,
    required this.liveMs,
    required this.showAll,
    required this.collapsed,
    required this.onToggleAll,
    this.paused = false,
  });

  final bool paused;
  final ActivityTimeline timeline;
  final ValueListenable<int> liveMs;
  final bool showAll;
  final int collapsed;
  final VoidCallback onToggleAll;

  @override
  Widget build(BuildContext context) {
    // Newest first.
    final tools = [...timeline.tools]..sort((a, b) => b.startMs.compareTo(a.startMs));
    final shown = showAll ? tools.length : (tools.length > collapsed ? collapsed : tools.length);
    final hidden = tools.length - shown;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _Elapsed(timeline: timeline, liveMs: liveMs, paused: paused),
        const SizedBox(height: MuSpace.x3),
        TimelineView(timeline: timeline, liveMs: liveMs),
        if (tools.isNotEmpty) ...[
          const SizedBox(height: MuSpace.x5),
          SectionLabel('Steps (${tools.length})'),
          const SizedBox(height: MuSpace.x2),
          MuCard(
            padding: EdgeInsets.zero,
            child: Column(
              children: [
                for (final (i, t) in tools.take(shown).indexed) ...[
                  if (i > 0) Container(height: 1, color: MuColors.line),
                  _ToolRow(tool: t, track: _trackName(timeline, t.track)),
                ],
              ],
            ),
          ),
        ],
        if (hidden > 0 || (showAll && tools.length > collapsed))
          Align(
            alignment: Alignment.centerLeft,
            child: MuButton(
              label: showAll ? 'Show fewer' : 'Show $hidden more',
              icon: showAll ? Icons.expand_less_rounded : Icons.expand_more_rounded,
              kind: MuButtonKind.ghost,
              onPressed: onToggleAll,
            ),
          ),
      ],
    );
  }

  static String _trackName(ActivityTimeline t, int i) {
    if (i < 0 || i >= t.tracks.length) return '';
    final tr = t.tracks[i];
    return tr.name.isNotEmpty ? tr.name : tr.role;
  }
}

/// "Timeline" with the run time, which ticks while the run is live.
class _Elapsed extends StatelessWidget {
  const _Elapsed({required this.timeline, required this.liveMs, this.paused = false});
  final ActivityTimeline timeline;
  final ValueListenable<int> liveMs;
  final bool paused;

  @override
  Widget build(BuildContext context) => SectionLabel(
        'Timeline',
        trailing: ValueListenableBuilder<int>(
          valueListenable: liveMs,
          builder: (_, live, __) {
            final ms = timeline.finished ? timeline.totalMs : live;
            final state = timeline.finished ? 'finished in' : (paused ? 'paused at' : 'running for');
            return Text('$state ${fmtClock(ms)}', semanticsLabel: 'Run $state ${fmtDuration(ms)}', style: MuText.tabular);
          },
        ),
      );
}

class _ToolRow extends StatelessWidget {
  const _ToolRow({required this.tool, required this.track});
  final ActivityTool tool;
  final String track;

  @override
  Widget build(BuildContext context) {
    final running = tool.endMs == null;
    final dur = running ? null : (tool.endMs! - tool.startMs).clamp(0, 1 << 40);
    return Semantics(
      container: true,
      label: '${tool.verb} ${tool.target}, ${running ? 'running' : fmtSplit(dur!)}${track.isEmpty ? '' : ', $track'}',
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: MuSpace.x3, vertical: MuSpace.x2),
        constraints: const BoxConstraints(minHeight: 44),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.center,
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text.rich(
                    TextSpan(
                      children: [
                        TextSpan(text: tool.verb, style: MuText.label),
                        if (tool.target.isNotEmpty)
                          TextSpan(text: '  ${tool.target}', style: MuText.mono.copyWith(fontSize: 12.5, color: MuColors.ink2)),
                      ],
                    ),
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                  ),
                  if (track.isNotEmpty) Text(track, style: MuText.caption, maxLines: 1, overflow: TextOverflow.ellipsis),
                ],
              ),
            ),
            const SizedBox(width: MuSpace.x2),
            if (running)
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  PulseDot(color: MuColors.signal, size: 7),
                  const SizedBox(width: 6),
                  Text('running', style: MuText.caption),
                ],
              )
            else
              Text(fmtSplit(dur!), style: MuText.tabular),
          ],
        ),
      ),
    );
  }
}
