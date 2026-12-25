import '../../protocol/protocol.dart';
import '../../state/session_store.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../material.dart';
import '../theme.dart';
import '../widgets/connection_banner.dart';
import '../widgets/pressable.dart';
import '../widgets/provider_mark.dart';
import '../widgets/stage_model_sheet.dart';
import '../widgets/top_bar.dart';

/// The models of the shown session: the lead and the stages after it. Tap one to change it between runs.
class ModelsScreen extends StatelessWidget {
  const ModelsScreen({super.key});

  static Future<void> open(BuildContext context) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => const ModelsScreen()));

  @override
  Widget build(BuildContext context) {
    final store = CoreScope.of(context).store;
    return Scaffold(
      backgroundColor: MuColors.bg0,
      body: SafeArea(
        bottom: false,
        child: Column(
          children: [
            const MuTopBar(title: 'Models', back: true),
            const ConnectionBanner(compact: true),
            Expanded(
              child: ListenableBuilder(
                listenable: Listenable.merge([store.nodes, store.header, store.caps, store.unsupported]),
                builder: (context, _) => ListView(
                  padding: const EdgeInsets.symmetric(horizontal: MuSpace.x4),
                  children: [_ChainCard(store: store, nodes: store.nodes.value)],
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _ChainCard extends StatelessWidget {
  const _ChainCard({required this.store, required this.nodes});
  final SessionStore store;
  final List<StageNode> nodes;

  @override
  Widget build(BuildContext context) {
    final running = store.header.value.running;
    final canChange = store.supports('set_stage_model') && store.supports('models') && store.caps.value.models;
    return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          for (var i = 0; i < nodes.length; i++) ...[
            if (i > 0) Container(height: 1, color: MuColors.line),
            _StageRow(
              node: nodes[i],
              index: i,
              onChange: canChange ? () => showStageModelSheet(context, store: store, stage: i, node: nodes[i]) : null,
              locked: running,
            ),
          ],
          if (canChange && running)
            Padding(
              padding: const EdgeInsets.only(top: MuSpace.x2),
              child: Text(
                'Models can only be changed between runs. Wait for the current run to finish or stop it.',
                style: MuText.caption,
              ),
            ),
          if (!canChange)
            Padding(
              padding: const EdgeInsets.only(top: MuSpace.x2),
              child: Text('Changing models from the phone needs a newer Mu desktop.', style: MuText.caption),
            ),
        ],
    );
  }
}

class _StageRow extends StatelessWidget {
  const _StageRow({required this.node, required this.index, required this.onChange, required this.locked});
  final StageNode node;
  final int index;
  final VoidCallback? onChange;
  final bool locked;

  @override
  Widget build(BuildContext context) {
    final detail = node.effort.isEmpty ? '' : 'Effort ${node.effort}';
    final label = '${node.role.isEmpty ? 'Stage ${index + 1}' : node.role}: ${node.model}${node.effort.isEmpty ? '' : ', effort ${node.effort}'}';
    final row = Container(
      width: double.infinity,
      padding: const EdgeInsets.symmetric(vertical: MuSpace.x3),
      child: Row(
        children: [
          ProviderMark(provider: '', model: node.model, size: 18),
          const SizedBox(width: MuSpace.x3),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(node.role.isEmpty ? 'Stage ${index + 1}' : node.role, style: MuText.caption),
                const SizedBox(height: 2),
                Text(node.model.isEmpty ? 'No model' : node.model, style: MuText.label, maxLines: 1, overflow: TextOverflow.ellipsis),
                if (detail.isNotEmpty) Text(detail, style: MuText.caption, maxLines: 2, overflow: TextOverflow.ellipsis),
              ],
            ),
          ),
          if (onChange != null)
            Icon(locked ? Icons.lock_outline_rounded : Icons.tune_rounded, size: 18, color: MuColors.ink3),
        ],
      ),
    );
    if (onChange == null) return Semantics(container: true, label: label, child: row);
    // A locked row stays fully readable; tapping it says why nothing happens.
    return Pressable(
      radius: MuRadius.sm,
      dimDisabled: false,
      semanticLabel: locked ? '$label. Locked while a run is active.' : '$label. Change model or effort.',
      onTap: locked ? () => showMuSnack(context, 'Models change between runs') : onChange,
      child: row,
    );
  }
}
