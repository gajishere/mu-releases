import '../../protocol/protocol.dart';
import '../core_scope.dart';
import '../errors.dart';
import '../format.dart';
import '../markdown/markdown_view.dart';
import '../material.dart';
import '../squad_logic.dart';
import '../theme.dart';
import '../widgets/common.dart';
import '../widgets/worker_card.dart';

/// Full-screen reader for one worker's output (`worker_output`). Selectable text, copy, formatted / plain
/// toggle. Shows the latest part ([fallback], the bubble tail) when the desktop cannot serve the full text.
class WorkerOutputScreen extends StatefulWidget {
  const WorkerOutputScreen({super.key, required this.id, required this.title, this.fallback = ''});

  /// Worker row id or delegated bubble id.
  final String id;
  final String title;

  /// Text to show if the full output is unavailable.
  final String fallback;

  static Future<void> open(BuildContext context, {required String id, required String title, String fallback = ''}) =>
      Navigator.of(context).push(
        MaterialPageRoute<void>(builder: (_) => WorkerOutputScreen(id: id, title: title, fallback: fallback)),
      );

  @override
  State<WorkerOutputScreen> createState() => _WorkerOutputScreenState();
}

class _WorkerOutputScreenState extends State<WorkerOutputScreen> {
  bool _loading = true;
  bool _raw = false;
  bool _truncated = false;
  String _text = '';
  Reply? _failure;
  bool _started = false;
  final ScrollController _scroll = ScrollController();

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_started) return;
    _started = true;
    _load();
  }

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    final store = CoreScope.of(context).store;
    setState(() {
      _loading = true;
      _failure = null;
    });
    final r = await store.workerOutput(widget.id);
    if (!mounted) return;
    setState(() {
      _loading = false;
      if (r.ok) {
        _text = r.text ?? '';
        _truncated = asBool(r.data['truncated']);
        _failure = null;
      } else {
        _failure = r;
      }
    });
    if (_isTail) _jumpToEnd();
  }

  /// The text is only the last part of the output (long output, or the bubble tail as a fallback).
  bool get _isTail => _failure != null ? widget.fallback.isNotEmpty : _truncated;

  /// A tail is read from its end: open there (twice, as markdown lays out lazily and the extent grows).
  void _jumpToEnd() {
    void go() {
      if (_scroll.hasClients) _scroll.jumpTo(_scroll.position.maxScrollExtent);
    }

    WidgetsBinding.instance.addPostFrameCallback((_) {
      go();
      WidgetsBinding.instance.addPostFrameCallback((_) => go());
    });
  }

  String get _shown => _failure != null ? widget.fallback : _text;

  /// Normalised status of this worker (or bubble), live from the store.
  String? _status(BuildContext context) {
    final store = CoreScope.of(context).store;
    for (final w in store.workers.value) {
      if (w.id == widget.id) return workerStatus(w.status);
    }
    for (final b in store.delegated.value) {
      if (b.id == widget.id) return b.hasError ? 'failed' : (b.streaming ? 'running' : 'done');
    }
    return null;
  }

  @override
  Widget build(BuildContext context) {
    final f = _failure;
    final unsupported = f != null && f.isUnsupported;
    final shown = _shown;
    return Scaffold(
      backgroundColor: MuColors.bg0,
      body: SafeArea(
        child: Column(
          children: [
            Container(
              decoration: BoxDecoration(border: Border(bottom: BorderSide(color: MuColors.line))),
              child: Row(
                children: [
                  MuIconButton(
                    icon: Icons.arrow_back_rounded,
                    label: 'Back',
                    color: MuColors.ink1,
                    onPressed: () => Navigator.of(context).maybePop(),
                  ),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Semantics(
                          header: true,
                          child: Text(
                            widget.title.isEmpty ? 'Worker output' : widget.title,
                            style: MuText.headline,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                        ListenableBuilder(
                          listenable: Listenable.merge([CoreScope.of(context).store.workers, CoreScope.of(context).store.delegated]),
                          builder: (context, _) {
                            final st = _status(context);
                            return Text.rich(
                              TextSpan(
                                children: [
                                  if (st != null)
                                    TextSpan(
                                      text: workerStatusWord(st),
                                      style: MuText.caption.copyWith(color: workerStatusColor(st), fontWeight: FontWeight.w500),
                                    ),
                                  if (st != null) const TextSpan(text: '  ·  '),
                                  const TextSpan(text: 'Full output'),
                                ],
                              ),
                              style: MuText.caption,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            );
                          },
                        ),
                      ],
                    ),
                  ),
                  MuIconButton(
                    icon: Icons.refresh_rounded,
                    label: 'Refresh output',
                    onPressed: _loading ? null : _load,
                  ),
                  MuIconButton(
                    icon: _raw ? Icons.article_outlined : Icons.code_rounded,
                    label: _raw ? 'Show formatted text' : 'Show plain text',
                    onPressed: shown.isEmpty ? null : () => setState(() => _raw = !_raw),
                  ),
                  MuIconButton(
                    icon: Icons.copy_rounded,
                    label: 'Copy output',
                    onPressed: shown.isEmpty ? null : () => copyWithToast(context, shown, what: 'Output copied'),
                  ),
                ],
              ),
            ),
            Expanded(
              child: _loading
                  ? Center(child: CircularProgressIndicator(strokeWidth: 2, color: MuColors.signal))
                  : ListView(
                      controller: _scroll,
                      padding: const EdgeInsets.all(MuSpace.x4),
                      children: [
                        if (f != null)
                          _Banner(
                            icon: Icons.info_outline_rounded,
                            text: unsupported
                                ? (shown.isEmpty
                                    ? 'This desktop version cannot send the full output. Update Mu on the desktop.'
                                    : 'This desktop version cannot send the full output. Showing the latest part only.')
                                : humanError(f),
                            action: unsupported ? null : ('Retry', _load),
                            color: MuColors.warn,
                          ),
                        if (f == null && _truncated)
                          _Banner(
                            icon: Icons.content_cut_rounded,
                            text: 'Long output: showing only the last part (up to 48 KB).',
                            color: MuColors.ink3,
                          ),
                        if (f == null && shown.isEmpty)
                          Padding(
                            padding: const EdgeInsets.only(top: MuSpace.x6),
                            child: Center(child: Text('This worker has not written anything yet.', style: MuText.bodySmall)),
                          )
                        else if (shown.isNotEmpty)
                          Padding(
                            padding: const EdgeInsets.only(top: MuSpace.x2),
                            child: SelectionArea(
                              child: _raw
                                  ? Text(shown, style: MuText.mono)
                                  : MarkdownView(data: shown),
                            ),
                          ),
                        const SizedBox(height: MuSpace.x6),
                        if (shown.isNotEmpty) Text('${fmtBytes(shown.length)} shown', style: MuText.caption),
                      ],
                    ),
            ),
          ],
        ),
      ),
    );
  }
}

class _Banner extends StatelessWidget {
  const _Banner({required this.icon, required this.text, this.action, Color? color}) : _color = color;
  final IconData icon;
  final String text;
  final (String, VoidCallback)? action;
  final Color? _color;
  Color get color => _color ?? MuColors.ink3;

  @override
  Widget build(BuildContext context) {
    return Container(
      margin: const EdgeInsets.only(bottom: MuSpace.x2),
      padding: const EdgeInsets.all(MuSpace.x3),
      decoration: muSurface(MuLevel.raised, border: color.withValues(alpha: 0.35)),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Icon(icon, size: 18, color: color),
          const SizedBox(width: MuSpace.x2),
          Expanded(child: Text(text, style: MuText.bodySmall)),
          if (action != null) MuButton(label: action!.$1, kind: MuButtonKind.ghost, onPressed: action!.$2),
        ],
      ),
    );
  }
}
