import '../../protocol/protocol.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../material.dart';
import '../theme.dart';
import 'common.dart';
import 'pressable.dart';
import 'session_actions.dart';

/// "2 messages waiting" above the composer: what goes out when the run ends. Tap to edit or remove them. An older
/// desktop only tells how many there are.
class QueueStrip extends StatelessWidget {
  const QueueStrip({super.key});

  @override
  Widget build(BuildContext context) {
    final store = CoreScope.of(context).store;
    return ListenableBuilder(
      listenable: Listenable.merge([store.held, store.header]),
      builder: (context, _) {
        final held = store.held.value;
        final n = held.isEmpty ? store.header.value.queued : held.length;
        if (n == 0) return const SizedBox.shrink();
        final text = n == 1 ? '1 message waiting' : '$n messages waiting';
        return Container(
          margin: const EdgeInsets.fromLTRB(MuSpace.x3, MuSpace.x2, MuSpace.x3, 0),
          decoration: muSurface(MuLevel.raised),
          clipBehavior: Clip.antiAlias,
          child: Pressable(
            radius: 0,
            dimDisabled: false,
            semanticLabel: held.isEmpty ? text : '$text. Edit or remove',
            onTap: held.isEmpty ? null : () => _openQueue(context),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: MuSpace.x3, vertical: MuSpace.x2),
              child: Row(
                children: [
                  Icon(Icons.schedule_rounded, size: 18, color: MuColors.warn),
                  const SizedBox(width: MuSpace.x2),
                  Expanded(
                    child: Text.rich(
                      TextSpan(children: [
                        TextSpan(text: text, style: MuText.label),
                        if (held.isNotEmpty) TextSpan(text: '   ${held.first.text}', style: MuText.caption),
                      ]),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  if (held.isNotEmpty) Icon(Icons.chevron_right_rounded, size: 20, color: MuColors.ink3),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

Future<void> _openQueue(BuildContext context) => showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      builder: (_) => const _QueueSheet(),
    );

class _QueueSheet extends StatelessWidget {
  const _QueueSheet();

  @override
  Widget build(BuildContext context) {
    final core = CoreScope.of(context);
    final store = core.store;
    return ListenableBuilder(
      listenable: Listenable.merge([store.held, store.header, core.connection]),
      builder: (context, _) {
        final items = store.held.value;
        final online = core.connection.isConnected;
        return ConstrainedBox(
          constraints: BoxConstraints(maxHeight: MediaQuery.sizeOf(context).height * 0.8),
          child: ListView(
            shrinkWrap: true,
            padding: EdgeInsets.fromLTRB(MuSpace.x4, 0, MuSpace.x4, MuSpace.x4 + MediaQuery.viewPaddingOf(context).bottom),
            children: [
              const SheetHandle(),
              Semantics(header: true, child: Text('Waiting messages', style: MuText.title)),
              const SizedBox(height: MuSpace.x1),
              Text(
                items.isEmpty ? 'Nothing is waiting any more.' : 'They are sent in this order when the run ends.',
                style: MuText.bodySmall,
              ),
              for (final m in items)
                Padding(
                  padding: const EdgeInsets.only(top: MuSpace.x3),
                  child: Row(
                    children: [
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(m.text, style: MuText.body, maxLines: 4, overflow: TextOverflow.ellipsis),
                            if (m.attachments > 0) Text('${m.attachments} attached', style: MuText.caption),
                            if (m.truncated) Text('Too long to edit on the phone.', style: MuText.caption),
                          ],
                        ),
                      ),
                      if (!m.truncated)
                        MuIconButton(icon: Icons.edit_outlined, label: 'Edit message', onPressed: online ? () => _edit(context, m) : null),
                      MuIconButton(
                        icon: Icons.delete_outline_rounded,
                        label: 'Remove message',
                        onPressed: online ? () => runAndReport(context, store.queueRemove(m.id)) : null,
                      ),
                    ],
                  ),
                ),
              if (items.isNotEmpty && !store.header.value.running)
                Padding(
                  padding: const EdgeInsets.only(top: MuSpace.x4),
                  child: MuButton(
                    label: 'Send now',
                    kind: MuButtonKind.primary,
                    expand: true,
                    onPressed: online ? () => runAndReport(context, store.queueSendNow()) : null,
                  ),
                ),
            ],
          ),
        );
      },
    );
  }

  Future<void> _edit(BuildContext context, HeldMessage m) => showDialog<void>(
        context: context,
        builder: (_) => _EditDialog(initial: m.text, save: (t) => CoreScope.of(context).store.queueEdit(m.id, t)),
      );
}

class _EditDialog extends StatefulWidget {
  const _EditDialog({required this.initial, required this.save});
  final String initial;
  final Future<Reply> Function(String text) save;

  @override
  State<_EditDialog> createState() => _EditDialogState();
}

class _EditDialogState extends State<_EditDialog> {
  late final TextEditingController _ctl = TextEditingController(text: widget.initial);
  String? _error;
  bool _busy = false;

  /// Closes only once the desktop took the edit: the message may have been sent meanwhile, or the link dropped,
  /// and the new text must not vanish with the dialog.
  Future<void> _save() async {
    final text = _ctl.text;
    if (text.trim().isEmpty || text == widget.initial) return Navigator.pop(context);
    setState(() => _busy = true);
    final r = await widget.save(text);
    if (!mounted) return;
    if (r.ok) return Navigator.pop(context);
    setState(() {
      _busy = false;
      _error = 'Not changed. ${humanError(r)}';
    });
  }

  @override
  void dispose() {
    _ctl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
        title: const Text('Edit message'),
        content: TextField(controller: _ctl, autofocus: true, minLines: 2, maxLines: 8, style: MuText.body, decoration: InputDecoration(errorText: _error, errorMaxLines: 4, errorStyle: MuText.caption.copyWith(color: MuColors.danger))),
        actions: [
          MuButton(label: 'Cancel', kind: MuButtonKind.ghost, onPressed: () => Navigator.pop(context)),
          MuButton(label: 'Save', kind: MuButtonKind.primary, loading: _busy, onPressed: _busy ? null : _save),
        ],
      );
}
