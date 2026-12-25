import '../../protocol/protocol.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../material.dart';
import '../theme.dart';
import 'common.dart';
import 'pressable.dart';

/// Whether the desktop reports this session as waiting for an approval or an answer.
bool sessionNeedsYou(SessionSummary s) => s.status == 'needs_approval' || s.status == 'needs_input' || s.needsInput;

/// Runs a command and shows its error, if any. Returns whether it worked.
Future<bool> runAndReport(BuildContext context, Future<Reply> job) async {
  final store = CoreScope.of(context).store;
  final r = await job;
  if (!r.ok) {
    refreshIfStale(store, r);
    if (context.mounted) showMuSnack(context, humanError(r), error: true);
  }
  return r.ok;
}

/// Bottom sheet with rename / pin / archive for one session.
Future<void> showSessionActions(BuildContext context, SessionSummary s) => showModalBottomSheet<void>(
      context: context,
      builder: (ctx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const SheetHandle(),
            Padding(
              padding: const EdgeInsets.fromLTRB(MuSpace.x5, MuSpace.x1, MuSpace.x5, MuSpace.x2),
              child: Align(
                alignment: Alignment.centerLeft,
                child: Text(s.title.isEmpty ? 'Untitled session' : s.title, style: MuText.label.copyWith(color: MuColors.ink2), maxLines: 1, overflow: TextOverflow.ellipsis),
              ),
            ),
            ...sessionActionRows(context, s, close: () => Navigator.pop(ctx)),
            const SizedBox(height: MuSpace.x2),
          ],
        ),
      ),
    );

/// The rows themselves; [context] outlives the sheet, [close] dismisses it.
List<Widget> sessionActionRows(BuildContext context, SessionSummary s, {required VoidCallback close}) {
  final store = CoreScope.of(context).store;
  return [
    if (store.supports('rename_session'))
      SheetAction(Icons.edit_outlined, 'Rename', () async {
        close();
        // The dialog owns its controller: it is disposed with the dialog's State, after the exit animation.
        final name = await showDialog<String>(context: context, builder: (_) => _RenameDialog(initial: s.title));
        if (name == null || name.trim().isEmpty || name.trim() == s.title || !context.mounted) return;
        await runAndReport(context, store.renameSession(s.id, name));
      }),
    if (store.supports('pin_session'))
      SheetAction(s.pinned ? Icons.push_pin_outlined : Icons.push_pin_rounded, s.pinned ? 'Unpin' : 'Pin to top', () {
        close();
        runAndReport(context, store.pinSession(s.id, !s.pinned));
      }),
    if (store.supports('archive_session'))
      SheetAction(s.archived ? Icons.unarchive_outlined : Icons.archive_outlined, s.archived ? 'Unarchive' : 'Archive', () {
        close();
        runAndReport(context, store.archiveSession(s.id, !s.archived));
      }),
  ];
}

class _RenameDialog extends StatefulWidget {
  const _RenameDialog({required this.initial});
  final String initial;

  @override
  State<_RenameDialog> createState() => _RenameDialogState();
}

class _RenameDialogState extends State<_RenameDialog> {
  late final TextEditingController _ctl = TextEditingController(text: widget.initial);

  @override
  void dispose() {
    _ctl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Rename session'),
      content: TextField(
        controller: _ctl,
        autofocus: true,
        maxLength: 80,
        style: MuText.body,
        textInputAction: TextInputAction.done,
        onSubmitted: (v) => Navigator.pop(context, v),
        decoration: const InputDecoration(hintText: 'Session name'),
      ),
      actions: [
        MuButton(label: 'Cancel', kind: MuButtonKind.ghost, onPressed: () => Navigator.pop(context)),
        MuButton(label: 'Rename', kind: MuButtonKind.primary, onPressed: () => Navigator.pop(context, _ctl.text)),
      ],
    );
  }
}

/// One 56 dp row of a bottom sheet.
class SheetAction extends StatelessWidget {
  const SheetAction(this.icon, this.label, this.onTap, {super.key, this.detail = ''});
  final IconData icon;
  final String label, detail;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) => Pressable(
        onTap: onTap,
        radius: 0,
        minSize: const Size(48, 56),
        semanticLabel: detail.isEmpty ? label : '$label. $detail',
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: MuSpace.x5, vertical: MuSpace.x2),
          child: Row(
            children: [
              Icon(icon, size: 22, color: MuColors.ink1),
              const SizedBox(width: MuSpace.x4),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisSize: MainAxisSize.min,
                  children: [Text(label, style: MuText.body), if (detail.isNotEmpty) Text(detail, style: MuText.caption)],
                ),
              ),
            ],
          ),
        ),
      );
}
