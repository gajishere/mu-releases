import '../../protocol/protocol.dart';
import '../core_scope.dart';
import '../material.dart';
import '../theme.dart';
import 'common.dart';
import 'session_actions.dart';

/// Whether the chat ends in an error. A command the user denied is their decision, not a failure to retry.
bool runFailed(MuEntry? last) => last is NoteEntry && last.isError && !last.text.startsWith('Denied: `');

/// The obvious next action after a run, as one button above the composer: run the plan that is ready, or try again
/// after an error. Everything else is in the session menu.
class NextStep extends StatefulWidget {
  const NextStep({super.key});

  @override
  State<NextStep> createState() => _NextStepState();
}

class _NextStepState extends State<NextStep> {
  bool _busy = false;

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final store = core.store;
    return ListenableBuilder(
      listenable: Listenable.merge([store.actions, store.entries, store.header, core.connection]),
      builder: (context, _) {
        final a = store.actions.value;
        final last = store.entries.value.lastOrNull;
        final failed = runFailed(last);
        final h = store.header.value;
        // The plan waits for a word from the user, as on the desktop.
        final research = !h.running && last is TurnEntry && !last.streaming && last.body.contains('```mu_research_plan');
        final (kind, label, icon) = research
            ? ('research', 'Start the research', Icons.travel_explore_rounded)
            : a.executePlan
            ? ('execute_plan', 'Run this plan', Icons.play_arrow_rounded)
            : (a.retry && failed ? ('retry', 'Try again', Icons.refresh_rounded) : ('', '', Icons.refresh_rounded));
        if (kind.isEmpty) return const SizedBox.shrink();
        final sid = store.sessionId;
        return Padding(
          padding: const EdgeInsets.fromLTRB(MuSpace.x4, MuSpace.x2, MuSpace.x4, MuSpace.x2),
          child: MuButton(
            label: label,
            icon: icon,
            kind: MuButtonKind.primary,
            expand: true,
            loading: _busy,
            onPressed: !core.connection.isConnected
                ? null
                : () async {
                    setState(() => _busy = true);
                    await runAndReport(context, kind == 'research' ? store.sendPrompt('/research start', sessionId: sid) : store.runAction(kind, sessionId: sid));
                    if (mounted) setState(() => _busy = false);
                  },
          ),
        );
      },
    );
  }
}
