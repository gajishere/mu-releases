import '../../protocol/protocol.dart';
import '../core_scope.dart';
import '../material.dart';
import '../motion.dart';
import '../theme.dart';
import 'pressable.dart';

/// The lead's checklist in one line above the composer. Tap it for all steps, in a sheet: a list that opens in place
/// can push its own close button off the screen.
class ChecklistCard extends StatelessWidget {
  const ChecklistCard({super.key});

  @override
  Widget build(BuildContext context) {
    final store = CoreScope.of(context).store;
    return ValueListenableBuilder<List<ChecklistItem>>(
      valueListenable: store.checklist,
      builder: (context, items, _) {
        if (items.isEmpty) return const SizedBox.shrink();
        final (done, failed) = _counts(items);
        final current = items.where((i) => i.status == ChecklistStatus.inProgress).firstOrNull ??
            items.where((i) => i.status == ChecklistStatus.pending).firstOrNull;
        return Container(
          margin: const EdgeInsets.fromLTRB(MuSpace.x3, MuSpace.x2, MuSpace.x3, 0),
          decoration: muSurface(MuLevel.raised, radius: MuRadius.lg),
          clipBehavior: Clip.antiAlias,
          child: Pressable(
            radius: 0,
            semanticLabel: 'Steps, $done of ${items.length} done${failed > 0 ? ', $failed failed' : ''}. Show all',
            onTap: () => showMuSheet<void>(context, (_) => const StepsSheet()),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: MuSpace.x3, vertical: MuSpace.x2),
              child: Row(
                children: [
                  _Ring(value: done / items.length, failed: failed > 0),
                  const SizedBox(width: MuSpace.x2),
                  Text('Steps', style: MuText.label),
                  const SizedBox(width: MuSpace.x2),
                  Text('$done/${items.length}', style: MuText.tabular.copyWith(color: MuColors.ink1)),
                  const SizedBox(width: MuSpace.x2),
                  Expanded(
                    child: Text.rich(
                      TextSpan(children: [
                        if (failed > 0)
                          TextSpan(text: '$failed failed  ', style: TextStyle(color: MuColors.danger, fontWeight: FontWeight.w500)),
                        TextSpan(text: current?.title ?? ''),
                      ]),
                      style: MuText.caption.copyWith(color: MuColors.ink2),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  Icon(Icons.expand_less_rounded, size: 20, color: MuColors.ink3),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

(int, int) _counts(List<ChecklistItem> items) => (
      items.where((i) => i.status == ChecklistStatus.done).length,
      items.where((i) => i.status == ChecklistStatus.failed).length,
    );

/// How far the steps are, as a ring that fills smoothly.
class _Ring extends StatelessWidget {
  const _Ring({required this.value, required this.failed});
  final double value;
  final bool failed;

  @override
  Widget build(BuildContext context) => ExcludeSemantics(
        child: TweenAnimationBuilder<double>(
          tween: Tween(end: value),
          duration: MuMotion.d(context, MuMotion.slow),
          curve: MuMotion.out,
          builder: (_, v, __) => SizedBox(
            width: 14,
            height: 14,
            child: CircularProgressIndicator(
              value: v,
              strokeWidth: 2.5,
              color: failed ? MuColors.danger : MuColors.ink1,
              backgroundColor: MuColors.lineStrong,
            ),
          ),
        ),
      );
}

/// All steps, live, in a sheet with a half and a full stop.
class StepsSheet extends StatelessWidget {
  const StepsSheet({super.key});

  @override
  Widget build(BuildContext context) {
    final store = CoreScope.of(context).store;
    return ValueListenableBuilder<List<ChecklistItem>>(
      valueListenable: store.checklist,
      builder: (context, items, _) => MuTallSheet(
        title: items.isEmpty ? 'Steps' : 'Steps  ${_counts(items).$1}/${items.length}',
        slivers: [
          SliverPadding(
            padding: const EdgeInsets.symmetric(horizontal: MuSpace.x5, vertical: MuSpace.x2),
            sliver: SliverList.list(
              children: [
                if (items.isEmpty) Text('There are no steps any more.', style: MuText.bodySmall),
                for (final i in items) _StepRow(i),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _StepRow extends StatelessWidget {
  const _StepRow(this.item);
  final ChecklistItem item;

  @override
  Widget build(BuildContext context) {
    final (icon, color, word) = switch (item.status) {
      ChecklistStatus.done => (Icons.check_circle_rounded, MuColors.ok, 'done'),
      ChecklistStatus.failed => (Icons.cancel_rounded, MuColors.danger, 'failed'),
      ChecklistStatus.inProgress => (Icons.timelapse_rounded, MuColors.signal, 'in progress'),
      ChecklistStatus.pending => (Icons.radio_button_unchecked_rounded, MuColors.ink3, 'pending'),
    };
    return Semantics(
      label: '${item.title}, $word',
      excludeSemantics: true,
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: MuSpace.x2),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Padding(
              padding: const EdgeInsets.only(top: 1),
              child: AnimatedSwitcher(
                duration: MuMotion.d(context, MuMotion.base),
                child: Icon(icon, key: ValueKey(item.status), size: 18, color: color),
              ),
            ),
            const SizedBox(width: MuSpace.x3),
            Expanded(
              child: Text(
                item.title,
                style: MuText.body.copyWith(
                  color: item.status == ChecklistStatus.pending ? MuColors.ink3 : MuColors.ink1,
                  decoration: item.status == ChecklistStatus.done ? TextDecoration.lineThrough : null,
                  decorationColor: MuColors.ink3,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
