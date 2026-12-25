import '../../protocol/protocol.dart';
import '../core_scope.dart';
import '../material.dart';
import '../theme.dart';
import 'pressable.dart';

/// Collapsible "Steps" card (the lead's checklist). Failed steps are shown as failed, not pending.
class ChecklistCard extends StatefulWidget {
  const ChecklistCard({super.key});

  @override
  State<ChecklistCard> createState() => _ChecklistCardState();
}

class _ChecklistCardState extends State<ChecklistCard> {
  bool _open = false;

  @override
  Widget build(BuildContext context) {
    final store = CoreScope.of(context).store;
    return ValueListenableBuilder<List<ChecklistItem>>(
      valueListenable: store.checklist,
      builder: (context, items, _) {
        if (items.isEmpty) return const SizedBox.shrink();
        final done = items.where((i) => i.status == ChecklistStatus.done).length;
        final failed = items.where((i) => i.status == ChecklistStatus.failed).length;
        final current = items.where((i) => i.status == ChecklistStatus.inProgress).firstOrNull ??
            items.where((i) => i.status == ChecklistStatus.pending).firstOrNull;
        final maxH = MediaQuery.sizeOf(context).height * 0.34;
        return Container(
          margin: const EdgeInsets.fromLTRB(MuSpace.x3, MuSpace.x2, MuSpace.x3, 0),
          decoration: muSurface(MuLevel.raised),
          clipBehavior: Clip.antiAlias,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Pressable(
                radius: 0,
                minSize: const Size(48, 48),
                semanticLabel: 'Steps, $done of ${items.length} done${failed > 0 ? ', $failed failed' : ''}. ${_open ? 'Collapse' : 'Expand'}',
                onTap: () => setState(() => _open = !_open),
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: MuSpace.x3, vertical: MuSpace.x2),
                  child: Row(
                    children: [
                      Text('Steps', style: MuText.label),
                      const SizedBox(width: MuSpace.x2),
                      Text('$done/${items.length}', style: MuText.tabular.copyWith(color: MuColors.ink1)),
                      const SizedBox(width: MuSpace.x2),
                      Expanded(
                        child: Text.rich(
                          TextSpan(children: [
                            if (failed > 0)
                              TextSpan(text: '$failed failed  ', style: TextStyle(color: MuColors.danger, fontWeight: FontWeight.w500)),
                            if (!_open) TextSpan(text: current?.title ?? ''),
                          ]),
                          style: MuText.caption.copyWith(color: MuColors.ink2),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                      Icon(_open ? Icons.expand_more_rounded : Icons.expand_less_rounded, size: 20, color: MuColors.ink3),
                    ],
                  ),
                ),
              ),
              if (_open)
                ConstrainedBox(
                  constraints: BoxConstraints(maxHeight: maxH),
                  child: ListView(
                    shrinkWrap: true,
                    padding: const EdgeInsets.fromLTRB(MuSpace.x3, 0, MuSpace.x3, MuSpace.x3),
                    children: [for (final i in items) _StepRow(i)],
                  ),
                ),
            ],
          ),
        );
      },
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
        padding: const EdgeInsets.symmetric(vertical: 6),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Padding(padding: const EdgeInsets.only(top: 1), child: Icon(icon, size: 18, color: color)),
            const SizedBox(width: MuSpace.x3),
            Expanded(
              child: Text(
                item.title,
                style: MuText.bodySmall.copyWith(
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
