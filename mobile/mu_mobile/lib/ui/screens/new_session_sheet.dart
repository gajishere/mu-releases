import '../../protocol/protocol.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../material.dart';
import '../motion.dart';
import '../widgets/session_actions.dart';
import 'session_screen.dart';

/// Starts a session: in a folder the user picks, or, on a desktop without `folders`, wherever the desktop starts it.
/// [replace]: it takes the open session's place.
Future<void> startNewSession(BuildContext context, {bool replace = false}) async {
  final store = CoreScope.of(context).store;
  String? folder;
  if (store.caps.value.folders) {
    folder = await showMuSheet<String>(context, (_) => const _FolderSheet());
    if (folder == null || !context.mounted) return;
  }
  final r = folder == '' && store.caps.value.chat ? await store.newChat() : await store.newSession(folder: folder);
  if (!context.mounted) return;
  if (!r.ok) {
    showMuSnack(context, humanError(r), error: true);
    return;
  }
  final id = asStr(r.data['session_id'], store.sessionId);
  await (replace ? SessionScreen.swap(context, id) : SessionScreen.open(context, id));
}

/// Gives the chat [sid] a folder; it goes on as a project session.
Future<void> chatToProject(BuildContext context, String sid) async {
  final store = CoreScope.of(context).store;
  final folder = await showMuSheet<String>(context, (_) => const _FolderSheet(title: 'Continue in', noFolder: false));
  if (folder == null || !context.mounted) return;
  await runAndReport(context, store.chatToProject(sid, folder));
}

/// "Where should it work?": the folders the desktop's sessions already use. Pops with the path ('' = no folder).
class _FolderSheet extends StatefulWidget {
  const _FolderSheet({this.title = 'New session in', this.noFolder = true});
  final String title;

  /// Also offers to start without one: a chat.
  final bool noFolder;

  @override
  State<_FolderSheet> createState() => _FolderSheetState();
}

class _FolderSheetState extends State<_FolderSheet> {
  late Future<List<MuFolder>?> _folders = CoreScope.of(context).store.folders();

  @override
  Widget build(BuildContext context) {
    return MuSheet(
      title: widget.title,
      child: FutureBuilder<List<MuFolder>?>(
              future: _folders,
              builder: (context, snap) {
                if (snap.connectionState != ConnectionState.done) {
                  return const SizedBox(height: 160, child: Center(child: CircularProgressIndicator(strokeWidth: 2)));
                }
                final list = snap.data;
                return Column(
                  children: [
                    if (widget.noFolder)
                      SheetAction(
                        Icons.chat_bubble_outline_rounded,
                        CoreScope.of(context).store.caps.value.chat ? 'New chat' : 'No folder',
                        () => Navigator.pop(context, ''),
                        detail: 'For questions that need no project files',
                      ),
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
                  ],
                );
              },
      ),
    );
  }
}
