import '../../protocol/protocol.dart';
import '../../state/session_store.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../material.dart';
import '../squad_logic.dart';
import '../theme.dart';
import '../ui_clock.dart';
import '../widgets/activity_section.dart';
import '../widgets/tab_gate.dart';
import '../widgets/worker_card.dart';

/// Workers tab: the desktop's worker rows merged with the worker chat bubbles, then the run's timeline. Failed and approval-waiting
/// workers come first, then running, queued and finished ones. Each card is collapsed (header, model, task,
/// one live line) and expands in place when tapped; which cards are open is remembered per worker id while
/// this screen lives. Rebuilds only when workers, bubbles, the model chain, the capabilities or the clock
/// freeze change; the second-by-second timers live inside the cards.
class SquadScreen extends StatefulWidget {
  const SquadScreen({super.key});

  @override
  State<SquadScreen> createState() => _SquadScreenState();
}

class _SquadScreenState extends State<SquadScreen> {
  final Set<String> _open = <String>{};

  void _toggle(String id, bool v) => setState(() => v ? _open.add(id) : _open.remove(id));

  @override
  Widget build(BuildContext context) {
    final store = CoreScope.of(context).store;
    final clock = UiClock.of(context);
    return GatedBuilder(
      listenable: Listenable.merge([store.workers, store.delegated, store.nodes, store.caps, store.activity, clock]),
      builder: (context) {
        final items = sortSquad(mergeSquad(store.workers.value, store.delegated.value));
        final nodes = store.nodes.value;
        final hasTimeline = store.activity.value?.tracks.isNotEmpty ?? false;
        final legacy = store.caps.value.isLegacy;
        final base = squadSubtitle(items);
        if (items.isEmpty && !hasTimeline) return const _Empty();
        return ListView(
          padding: EdgeInsets.fromLTRB(MuSpace.x4, MuSpace.x4, MuSpace.x4, MuSpace.x6 + MediaQuery.viewPaddingOf(context).bottom),
          children: [
            if (items.isNotEmpty) ...[
              Text(clock.paused ? '$base  ·  paused, offline' : '$base', style: MuText.bodySmall),
              const SizedBox(height: MuSpace.x3),
            ] else ...[
              Text('No workers in this run. The lead did it alone.', style: MuText.bodySmall),
              const SizedBox(height: MuSpace.x4),
            ],
            for (final it in items)
              Padding(
                key: ValueKey('squad-${it.id}'),
                padding: const EdgeInsets.only(bottom: MuSpace.x3),
                child: _row(context, store, clock, it, nodes),
              ),
            if (legacy)
              Text('Update Mu on the desktop to see live worker status here.', style: MuText.caption),
            if (items.isNotEmpty && hasTimeline) const SizedBox(height: MuSpace.x4),
            const ActivitySection(),
          ],
        );
      },
    );
  }

  Widget _row(BuildContext context, SessionStore store, UiClock clock, SquadItem it, List<StageNode> nodes) {
    final w = it.worker;
    final open = _open.contains(it.id);
    if (w == null) {
      return BubbleCard(bubble: it.bubble!, number: it.number, expanded: open, onExpandedChanged: (v) => _toggle(it.id, v));
    }
    final stage = stageFor(w.role, nodes);
    final sid = store.sessionId; // the session this card was built for (guard id of the cancel)
    return WorkerCard(
      worker: w,
      bubble: it.bubble,
      number: it.number,
      effort: stage?.effort ?? '',
      sandbox: stage?.sandbox ?? '',
      clock: clock.now,
      paused: clock.paused,
      expanded: open,
      onExpandedChanged: (v) => _toggle(it.id, v),
      onCancel: () async {
        final r = await store.cancelWorker(w.id, sessionId: sid);
        if (!r.ok) refreshIfStale(store, r);
        if (!r.ok && context.mounted) showMuSnack(context, humanError(r), error: true);
      },
    );
  }
}

class _Empty extends StatelessWidget {
  const _Empty();

  @override
  Widget build(BuildContext context) {
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(MuSpace.x8),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              'No workers yet.',
              textAlign: TextAlign.center,
              style: MuText.body,
            ),
            const SizedBox(height: MuSpace.x2),
            Text(
              'When the lead hands out work, each worker and the timeline of the run show up here.',
              textAlign: TextAlign.center,
              style: MuText.caption,
            ),
          ],
        ),
      ),
    );
  }
}
