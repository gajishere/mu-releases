import '../../protocol/protocol.dart';
import '../../state/session_store.dart';
import '../core_scope.dart';
import '../format.dart';
import '../material.dart';
import '../theme.dart';
import 'common.dart';
import 'live_clock.dart';

/// Pure text for the lead's live status, e.g. `Running command` / `cargo test`.
({String label, String? target}) leadStatus(LeadInfo? lead) {
  if (lead == null) return (label: 'Working', target: null);
  switch (lead.wait) {
    case 'tool':
      final verb = lead.toolVerb;
      final v = verb.toLowerCase();
      final label = switch (v) {
        'bash' || 'shell' || 'run' || 'exec' || 'command' => 'Running command',
        'read' => 'Reading',
        'edit' || 'write' || 'patch' || 'apply_patch' => 'Editing',
        'grep' || 'glob' || 'search' || 'find' => 'Searching',
        'workers' => 'Waiting for workers',
        '' => 'Running a tool',
        _ => verb,
      };
      return (label: label, target: lead.toolTarget.isEmpty ? null : lead.toolTarget);
    case 'workers':
      return (label: 'Waiting for workers', target: null);
    case 'model':
      return (label: 'Thinking', target: null);
    case 'approval':
      return (label: 'Waiting for your approval', target: null);
    default:
      return (label: 'Working', target: null);
  }
}

/// The one line that says what the session is doing: offline, waiting for the user, the lead's current step with the
/// run time, a review, or (idle) where the session works. It ticks from the desktop clock and stops while offline.
class SessionStatusLine extends StatefulWidget {
  const SessionStatusLine({super.key});

  @override
  State<SessionStatusLine> createState() => _SessionStatusLineState();
}

class _SessionStatusLineState extends State<SessionStatusLine> {
  late final SessionStore _store = CoreScope.of(context).store;
  late int _anchor = _store.serverNowMs();

  @override
  void initState() {
    super.initState();
    _store.lead.addListener(_onLead);
  }

  void _onLead() => _anchor = _store.serverNowMs();

  @override
  void dispose() {
    _store.lead.removeListener(_onLead);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final conn = CoreScope.of(context).connection;
    final store = _store;
    return ListenableBuilder(
      listenable: Listenable.merge([conn, store.header, store.approval, store.question, store.lead]),
      builder: (context, _) {
        final h = store.header.value;
        if (!conn.isConnected) {
          return LiveClock(
            interval: const Duration(seconds: 15),
            builder: (_) {
              final at = store.lastUpdateAt;
              return _line(at == null ? 'Offline' : 'Last update ${fmtAgo(muNow().difference(at))}', semantic: 'Offline');
            },
          );
        }
        if (store.approval.value != null || store.question.value != null) {
          return _line('Needs you', color: MuColors.signal, dot: StatusDot(color: MuColors.signal));
        }
        if (h.running) {
          return LiveClock(
            builder: (_) {
              final lead = store.lead.value;
              final st = leadStatus(lead);
              final total = lead == null ? null : lead.elapsedMs + (store.serverNowMs() - _anchor).clamp(0, 1 << 40);
              final what = st.target == null ? st.label : '${st.label}: ${st.target}';
              return _line(
                what,
                time: total == null ? null : fmtClock(total),
                semantic: what,
                color: MuColors.ink2,
                dot: PulseDot(color: MuColors.signal),
              );
            },
          );
        }
        if (h.reviewing) return _line('Reviewing the changes', color: MuColors.ink2, dot: PulseDot(color: MuColors.signal));
        final where = h.chat ? 'Chat' : [h.project, h.branch].where((s) => s.isNotEmpty).join(' / ');
        return _line([if (h.stoppedByUser) 'Stopped', if (where.isNotEmpty) where].join('  ·  '));
      },
    );
  }

  /// [time] goes last: its digits change width while it counts, and nothing after it may move.
  Widget _line(String text, {String? semantic, Color? color, Widget? dot, String? time}) => Row(
        children: [
          if (dot != null) ...[dot, const SizedBox(width: 6)],
          Flexible(
            child: Text(text, semanticsLabel: semantic, style: MuText.tabular.copyWith(color: color), maxLines: 1, overflow: TextOverflow.ellipsis),
          ),
          if (time != null) ExcludeSemantics(child: Text('  $time', style: MuText.tabular)),
        ],
      );
}
