import '../../protocol/protocol.dart';
import '../../state/session_store.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../format.dart';
import '../material.dart';
import '../motion.dart';
import '../screens/models_screen.dart';
import '../screens/new_session_sheet.dart';
import '../theme.dart';
import 'chat_extras.dart';
import 'common.dart';
import 'session_actions.dart';

/// Asks first, then compacts the conversation of session [sid].
Future<void> compactSession(BuildContext context, SessionStore store, String sid) async {
  final ok = await confirmDialog(
    context,
    title: 'Compact this conversation?',
    message: 'The desktop summarises the history to free up context. '
        'The summary replaces the detailed memory of earlier steps. This cannot be undone.',
    confirmLabel: 'Compact',
  );
  if (!ok || !context.mounted) return;
  if (await runAndReport(context, store.compact(sessionId: sid)) && context.mounted) {
    showMuSnack(context, 'Compacting on the desktop.');
  }
}

/// Everything about a session that is not the conversation: context, plan mode, models, review, retry, and the
/// session's own rename / pin / archive.
/// [anchor] is the menu's button; [context] outlives the menu.
Future<void> showSessionMenu(BuildContext context, BuildContext anchor, SessionSummary? summary) {
  final core = CoreScope.of(context);
  final store = core.store;
  final sid = store.sessionId; // the session the menu was opened for: the guard id of every action in it
  return showMuMenu(
    anchor,
    (ctx) {
      void close() => Navigator.pop(ctx);
      return ListenableBuilder(
        listenable: Listenable.merge([store.header, store.context, store.nodes, store.actions, store.caps, store.unsupported, core.connection]),
        builder: (ctx, _) {
          final h = store.header.value;
          final c = store.context.value;
          final nodes = store.nodes.value;
          final actions = store.actions.value;
          final online = core.connection.isConnected;
          return Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              if (c != null && c.cap > 0) _ContextRow(c),
              if (store.supports('compact'))
                SheetAction(Icons.compress_rounded, 'Compact conversation', !online || h.running
                    ? null
                    : () {
                        close();
                        compactSession(context, store, sid);
                      }, dense: true, detail: h.running ? 'Available when the run ends' : 'Summarises earlier steps to free up context'),
              if (h.chat && store.caps.value.chat)
                SheetAction(Icons.drive_file_move_outlined, 'Continue in a project', !online || h.running
                    ? null
                    : () {
                        close();
                        chatToProject(context, sid);
                      }, dense: true, detail: h.running ? 'Available when the run ends' : 'Gives this chat a folder to work in'),
              if (!h.chat && store.caps.value.modes)
                SheetAction(Icons.map_outlined, 'Mode', !online
                    ? null
                    : () {
                        close();
                        pickMode(context, store, sid);
                      }, dense: true, detail: kModes.firstWhere((m) => m.$1 == h.mode, orElse: () => kModes.first).$2)
              else if (!h.chat && store.supports('set_plan_mode'))
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: MuSpace.x4),
                  child: SwitchRow(
                    icon: Icons.map_outlined,
                    title: 'Plan mode',
                    subtitle: 'The lead plans first and changes nothing',
                    value: h.planMode,
                    onChanged: online ? (v) => runAndReport(ctx, store.setPlanMode(v, sessionId: sid)) : null,
                  ),
                ),
              if (nodes.isNotEmpty)
                SheetAction(Icons.tune_rounded, 'Models', () {
                  close();
                  ModelsScreen.open(context);
                }, dense: true, detail: [nodes.first.model, if (nodes.length > 1) '${nodes.length - 1} more'].join('  ·  ')),
              if (actions.review)
                SheetAction(Icons.rate_review_outlined, 'Review the changes', !online
                    ? null
                    : () {
                        close();
                        runAndReport(context, store.runAction('review', sessionId: sid));
                      }, dense: true),
              if (actions.check)
                SheetAction(Icons.fact_check_outlined, 'Check the work', !online
                    ? null
                    : () {
                        close();
                        runAndReport(context, store.runAction('check', sessionId: sid));
                      }, dense: true, detail: 'Runs the project\'s own tests'),
              if (actions.retry)
                SheetAction(Icons.refresh_rounded, 'Run the last message again', !online
                    ? null
                    : () {
                        close();
                        runAndReport(context, store.runAction('retry', sessionId: sid));
                      }, dense: true),
              if (summary != null) ...[
                Divider(height: MuSpace.x4, color: MuColors.line),
                ...sessionActionRows(context, summary, close: close, dense: true),
              ],
            ],
          );
        },
      );
    },
  );
}

class _ContextRow extends StatelessWidget {
  const _ContextRow(this.c);
  final ContextInfo c;

  @override
  Widget build(BuildContext context) {
    final pct = c.pct.isNaN ? 0.0 : c.pct.clamp(0, 100).toDouble();
    return Padding(
      padding: const EdgeInsets.fromLTRB(MuSpace.x4, MuSpace.x2, MuSpace.x4, MuSpace.x2),
      child: Semantics(
        label: 'Context ${pct.toStringAsFixed(0)} percent full',
        excludeSemantics: true,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Expanded(child: Text('Context', style: MuText.label)),
                Text('${fmtTokens(c.used)} of ${fmtTokens(c.cap)}', style: MuText.tabular),
              ],
            ),
            const SizedBox(height: MuSpace.x2),
            ClipRRect(
              borderRadius: BorderRadius.circular(3),
              child: LinearProgressIndicator(value: pct / 100, minHeight: 6, backgroundColor: MuColors.bg3, color: usageColor(pct)),
            ),
          ],
        ),
      ),
    );
  }
}
