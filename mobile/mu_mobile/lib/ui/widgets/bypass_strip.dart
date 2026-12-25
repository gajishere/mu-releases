import '../../state/session_store.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../material.dart';
import '../theme.dart';
import 'common.dart';

/// Warning at the top of every screen while the desktop runs with approvals off (bypass).
class BypassStrip extends StatefulWidget {
  const BypassStrip({super.key});

  @override
  State<BypassStrip> createState() => _BypassStripState();
}

class _BypassStripState extends State<BypassStrip> {
  bool _busy = false;
  late final SessionStore store = CoreScope.of(context).store;

  Future<void> _off() async {
    if (_busy) return;
    setState(() => _busy = true);
    final r = await store.setBypassOff();
    if (!mounted) return;
    setState(() => _busy = false);
    if (r.ok) {
      showMuSnack(context, 'Approvals are back on.');
    } else {
      showMuSnack(context, humanError(r), error: true);
    }
  }

  @override
  Widget build(BuildContext context) {
    return ValueListenableBuilder<SessionHeader>(
      valueListenable: store.header,
      builder: (context, h, _) {
        if (!h.bypass) return const SizedBox.shrink();
        final canOff = store.supports('set_bypass');
        return Semantics(
          container: true,
          liveRegion: true,
          child: Container(
            width: double.infinity,
            padding: const EdgeInsets.fromLTRB(MuSpace.x4, MuSpace.x1, MuSpace.x2, MuSpace.x1),
            decoration: BoxDecoration(
              color: MuColors.bg1,
              border: Border.symmetric(horizontal: BorderSide(color: MuColors.line)),
            ),
            child: Builder(builder: (context) {
              final action = !canOff
                  ? null
                  : MuButton(
                      label: 'Turn on',
                      kind: MuButtonKind.ghost,
                      loading: _busy,
                      semanticLabel: 'Turn on approvals',
                      onPressed: _off,
                    );
              final label = Text('Approvals are off on the desktop', style: MuText.label, maxLines: 3, overflow: TextOverflow.ellipsis);
              // At very large text sizes the action goes under the text instead of squeezing it.
              final stacked = MediaQuery.textScalerOf(context).scale(13) > 13 * 1.35;
              if (stacked) {
                return Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Padding(padding: const EdgeInsets.only(top: 2), child: Icon(Icons.shield_outlined, size: 20, color: MuColors.danger)),
                        const SizedBox(width: MuSpace.x3),
                        Expanded(child: label),
                      ],
                    ),
                    if (action != null) Align(alignment: Alignment.centerRight, child: action),
                  ],
                );
              }
              return Row(
                children: [
                  Icon(Icons.shield_outlined, size: 20, color: MuColors.danger),
                  const SizedBox(width: MuSpace.x3),
                  Expanded(child: label),
                  if (action != null) action,
                ],
              );
            }),
          ),
        );
      },
    );
  }
}

/// Turns the desktop's approvals back on from Settings (asks first; the strip does it in one tap).
Future<void> turnBypassOff(BuildContext context) async {
  final store = CoreScope.of(context).store;
  final ok = await confirmDialog(
    context,
    title: 'Turn approvals back on?',
    message: 'The desktop will ask for approval again before running commands.',
    confirmLabel: 'Turn on approvals',
  );
  if (!ok) return;
  final r = await store.setBypassOff();
  if (context.mounted) showMuSnack(context, r.ok ? 'Approvals are back on.' : humanError(r), error: !r.ok);
}
