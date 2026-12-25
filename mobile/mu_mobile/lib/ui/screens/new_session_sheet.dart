import '../../protocol/protocol.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../material.dart';
import '../theme.dart';
import '../widgets/common.dart';
import '../widgets/session_actions.dart';
import 'session_screen.dart';

/// Starts a session: in a folder the user picks, or, on a desktop without `folders`, wherever the desktop starts it.
Future<void> startNewSession(BuildContext context) async {
  final store = CoreScope.of(context).store;
  String? folder;
  if (store.caps.value.folders) {
    folder = await showModalBottomSheet<String>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      builder: (_) => const _FolderSheet(),
    );
    if (folder == null || !context.mounted) return;
  }
  final r = await store.newSession(folder: folder);
  if (!context.mounted) return;
  if (!r.ok) {
    showMuSnack(context, humanError(r), error: true);
    return;
  }
  final id = asStr(r.data['session_id'], store.sessionId);
  await SessionScreen.open(context, id);
}

/// "Where should it work?": the folders the desktop's sessions already use. Pops with the path ('' = no folder).
class _FolderSheet extends StatefulWidget {
  const _FolderSheet();

  @override
  State<_FolderSheet> createState() => _FolderSheetState();
}

class _FolderSheetState extends State<_FolderSheet> {
  late Future<List<MuFolder>?> _folders = CoreScope.of(context).store.folders();

  @override
  Widget build(BuildContext context) {
    return ConstrainedBox(
      constraints: BoxConstraints(maxHeight: MediaQuery.sizeOf(context).height * 0.8),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          const SheetHandle(),
          Padding(
            padding: const EdgeInsets.fromLTRB(MuSpace.x5, MuSpace.x1, MuSpace.x5, MuSpace.x2),
            child: Semantics(header: true, child: Text('New session in', style: MuText.title)),
          ),
          Flexible(
            child: FutureBuilder<List<MuFolder>?>(
              future: _folders,
              builder: (context, snap) {
                if (snap.connectionState != ConnectionState.done) {
                  return const SizedBox(height: 160, child: Center(child: CircularProgressIndicator(strokeWidth: 2)));
                }
                final list = snap.data;
                return ListView(
                  shrinkWrap: true,
                  padding: EdgeInsets.only(bottom: MuSpace.x4 + MediaQuery.viewPaddingOf(context).bottom),
                  children: [
                    if (list == null)
                      SheetAction(Icons.refresh_rounded, 'Try again', () => setState(() => _folders = CoreScope.of(context).store.folders()),
                          detail: 'The desktop did not send its folders.')
                    else
                      for (final f in list)
                        SheetAction(
                          Icons.folder_outlined,
                          f.name.isEmpty ? f.path : f.name,
                          () => Navigator.pop(context, f.path),
                          detail: [f.path, if (f.branch.isNotEmpty) f.branch].join('  ·  '),
                        ),
                    SheetAction(Icons.chat_bubble_outline_rounded, 'No folder', () => Navigator.pop(context, ''),
                        detail: 'For questions that need no project files.'),
                  ],
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}
