import '../../protocol/protocol.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../material.dart';
import '../theme.dart';
import '../widgets/common.dart';
import '../widgets/connection_banner.dart';
import '../widgets/top_bar.dart';
import 'changes_screen.dart';

/// The diff of one file, read-only. Long lines wrap: on a phone that reads better than scrolling sideways.
class DiffScreen extends StatefulWidget {
  const DiffScreen({super.key, required this.sessionId, required this.file});
  final String sessionId;
  final DiffFile file;

  static Future<void> open(BuildContext context, String sessionId, DiffFile file) => Navigator.of(context)
      .push(MaterialPageRoute<void>(builder: (_) => DiffScreen(sessionId: sessionId, file: file)));

  @override
  State<DiffScreen> createState() => _DiffScreenState();
}

class _DiffScreenState extends State<DiffScreen> {
  late Future<Reply> _reply = _fetch();

  Future<Reply> _fetch() => CoreScope.of(context).store.diffFile(widget.sessionId, widget.file.path);

  @override
  Widget build(BuildContext context) {
    final path = widget.file.path;
    final cut = path.lastIndexOf('/');
    return Scaffold(
      backgroundColor: MuColors.bg0,
      body: SafeArea(
        bottom: false,
        child: Column(
          children: [
            MuTopBar(
              title: path.substring(cut + 1),
              subtitle: cut < 0 ? null : path.substring(0, cut),
              back: true,
              actions: [Padding(padding: const EdgeInsets.only(right: MuSpace.x3), child: DiffCounts(widget.file))],
            ),
            const ConnectionBanner(compact: true),
            Expanded(
              child: FutureBuilder<Reply>(
                future: _reply,
                builder: (context, snap) {
                  final r = snap.data;
                  if (r == null || snap.connectionState != ConnectionState.done) {
                    return const Center(child: CircularProgressIndicator(strokeWidth: 2));
                  }
                  if (!r.ok) {
                    return _message(humanError(r), retry: () => setState(() => _reply = _fetch()));
                  }
                  final lines = [for (final l in mapsOf(r.data['lines'])) DiffLine.parse(l)];
                  if (lines.isEmpty) {
                    return _message(widget.file.binary ? 'This is a binary file, so there is no text to show.' : 'This file has no text changes.');
                  }
                  final truncated = asBool(r.data['truncated']);
                  return SelectionArea(
                    child: ListView.builder(
                      padding: EdgeInsets.only(bottom: MuSpace.x6 + MediaQuery.viewPaddingOf(context).bottom),
                      itemCount: lines.length + (truncated ? 1 : 0),
                      itemBuilder: (_, i) => i < lines.length
                          ? _Line(lines[i])
                          : Padding(
                              padding: const EdgeInsets.all(MuSpace.x4),
                              child: Text('The rest of this diff is only on the desktop.', style: MuText.caption),
                            ),
                    ),
                  );
                },
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _message(String text, {VoidCallback? retry}) => Center(
        child: Padding(
          padding: const EdgeInsets.all(MuSpace.x8),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(text, textAlign: TextAlign.center, style: MuText.body.copyWith(color: MuColors.ink2)),
              if (retry != null) ...[
                const SizedBox(height: MuSpace.x4),
                MuButton(label: 'Try again', kind: MuButtonKind.secondary, onPressed: retry),
              ],
            ],
          ),
        ),
      );
}

class _Line extends StatelessWidget {
  const _Line(this.line);
  final DiffLine line;

  @override
  Widget build(BuildContext context) {
    final (fill, color, sign, spoken) = switch (line.kind) {
      DiffLineKind.header => (MuColors.bg2, MuColors.ink3, '', ''),
      DiffLineKind.added => (MuColors.addedSoft, MuColors.ink1, '+', 'Added: '),
      DiffLineKind.removed => (MuColors.dangerSoft, MuColors.ink1, '\u2212', 'Removed: '),
      DiffLineKind.context => (null, MuColors.ink2, '', ''),
    };
    return Container(
      color: fill,
      padding: const EdgeInsets.fromLTRB(MuSpace.x2, 1, MuSpace.x3, 1),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SelectionContainer.disabled(
            child: SizedBox(
              width: MediaQuery.textScalerOf(context).scale(14),
              child: ExcludeSemantics(
                child: Text(sign, style: MuText.mono.copyWith(fontSize: 12, color: line.kind == DiffLineKind.added ? MuColors.added : MuColors.danger)),
              ),
            ),
          ),
          Expanded(
            child: Text(line.text, semanticsLabel: '$spoken${line.text}', style: MuText.mono.copyWith(fontSize: 12, color: color)),
          ),
        ],
      ),
    );
  }
}
