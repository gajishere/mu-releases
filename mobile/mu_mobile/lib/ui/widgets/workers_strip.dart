import '../../protocol/protocol.dart';
import '../core_scope.dart';
import '../format.dart';
import '../material.dart';
import '../theme.dart';
import 'common.dart';
import 'live_clock.dart';
import 'pressable.dart';
import 'provider_mark.dart';

/// Compact "Workers" summary shown in the transcript after the lead turn the delegated workers belong
/// to. Tapping it opens the Workers tab (where the full worker bubbles live).
class WorkersStrip extends StatelessWidget {
  const WorkersStrip(this.items, {super.key});

  final List<DelegatedTurn> items;

  static const int _maxLines = 4;

  @override
  Widget build(BuildContext context) {
    final running = items.where((d) => d.streaming).length;
    final shown = items.take(_maxLines).toList();
    final title = running > 0 ? 'Workers · $running running' : 'Workers · ${items.length} done';
    return Padding(
      padding: const EdgeInsets.only(bottom: MuSpace.x4),
      child: Pressable(
        radius: MuRadius.md,
        minSize: const Size(48, 56),
        semanticLabel: '$title. Open the Workers tab.',
        onTap: () {
          final s = ShellScope.maybeOf(context);
          if (s != null) s.tab.value = ShellScope.squad;
        },
        child: MuCard(
          padding: const EdgeInsets.symmetric(horizontal: MuSpace.x3, vertical: MuSpace.x2),
          header: Row(
            children: [
              Expanded(child: Text(title, style: MuText.label, maxLines: 1, overflow: TextOverflow.ellipsis)),
              Icon(Icons.chevron_right_rounded, size: 18, color: MuColors.ink3),
            ],
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final d in shown) _Line(d),
              if (items.length > shown.length)
                Padding(
                  padding: const EdgeInsets.only(top: MuSpace.x1),
                  child: Text('+${items.length - shown.length} more', style: MuText.caption),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

class _Line extends StatelessWidget {
  const _Line(this.d);
  final DelegatedTurn d;

  @override
  Widget build(BuildContext context) {
    final last = d.hasError ? d.error : lastLine(d.bodyTail, max: 90);
    final text = last.isNotEmpty
        ? last
        : (d.lastTool != null ? '${d.lastTool!.verb} ${d.lastTool!.target}'.trim() : (d.streaming ? 'Starting…' : 'No output'));
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Padding(
            padding: const EdgeInsets.only(top: 2),
            child: ProviderMark(provider: d.provider, model: d.model, size: 14),
          ),
          const SizedBox(width: MuSpace.x2),
          Expanded(
            child: Text.rich(
              TextSpan(
                children: [
                  TextSpan(text: d.role.isEmpty ? 'Worker' : d.role, style: MuText.label),
                  TextSpan(
                    text: '  $text',
                    style: MuText.caption.copyWith(color: d.hasError ? MuColors.danger : MuColors.ink2),
                  ),
                ],
              ),
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          const SizedBox(width: MuSpace.x2),
          Padding(
            padding: const EdgeInsets.only(top: 5),
            child: d.streaming
                ? PulseDot(color: MuColors.signal, size: 7)
                : Icon(d.hasError ? Icons.error_outline_rounded : Icons.check_rounded, size: 14, color: d.hasError ? MuColors.danger : MuColors.ok),
          ),
        ],
      ),
    );
  }
}
