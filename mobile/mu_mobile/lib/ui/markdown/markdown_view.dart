import 'package:flutter/gestures.dart';

import 'package:url_launcher/url_launcher.dart';

import '../errors.dart';
import '../material.dart';
import '../motion.dart';
import '../theme.dart';
import '../widgets/chat_extras.dart';
import '../widgets/common.dart';
import '../widgets/session_actions.dart';
import '../widgets/pressable.dart';
import 'markdown_parser.dart';

/// Renders markdown. While a reply streams, only its last blocks are parsed and built again.
class MarkdownView extends StatefulWidget {
  const MarkdownView({super.key, required this.data, this.style});

  final String data;
  final TextStyle? style;

  /// Test hook: number of times any [MarkdownView] parsed its body.
  @visibleForTesting
  static int debugParseCount = 0;

  @override
  State<MarkdownView> createState() => _MarkdownViewState();
}

class _MarkdownViewState extends State<MarkdownView> {
  final MarkdownStream _doc = MarkdownStream();

  /// Block -> its widget and link recognizers. The same widget instance lets Flutter skip the block.
  Map<MdBlock, (Widget, List<TapGestureRecognizer>)> _built = Map.identity();
  List<TapGestureRecognizer> _recs = [];
  bool _light = MuColors.isLight;

  @override
  void initState() {
    super.initState();
    _parse();
  }

  void _parse() {
    MarkdownView.debugParseCount++;
    _doc.update(widget.data);
  }

  @override
  void didUpdateWidget(MarkdownView old) {
    super.didUpdateWidget(old);
    if (old.data != widget.data) _parse();
    if (old.style != widget.style) _forget(_built);
  }

  @override
  void dispose() {
    _forget(_built);
    super.dispose();
  }

  void _forget(Map<MdBlock, (Widget, List<TapGestureRecognizer>)> built) {
    for (final r in built.values.expand((b) => b.$2)) {
      r.dispose();
    }
    built.clear();
  }

  TextStyle get _base => widget.style ?? MuText.body;

  @override
  Widget build(BuildContext context) {
    if (_light != MuColors.isLight) _forget(_built);
    _light = MuColors.isLight;
    final old = _built;
    _built = Map.identity();
    final kids = <Widget>[];
    for (final b in _doc.blocks) {
      if (kids.isNotEmpty) kids.add(const SizedBox(height: MuSpace.x2));
      var hit = old.remove(b) ?? _built[b];
      if (hit == null) {
        _recs = [];
        hit = (_block(context, b, _base), _recs);
      }
      _built[b] = hit;
      kids.add(hit.$1);
    }
    _forget(old);
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, mainAxisSize: MainAxisSize.min, children: kids);
  }

  Widget _block(BuildContext context, MdBlock b, TextStyle base) {
    switch (b) {
      case MdParagraph():
        return Text.rich(_rich(context, b.spans, base), softWrap: true);
      case MdHeading():
        final size = switch (b.level) { 1 => 20.0, _ => 15.0 }; // title role / body role, no half-steps
        final hs = base.copyWith(fontSize: size, fontWeight: FontWeight.w500, height: 1.3, letterSpacing: 0);
        return Padding(
          padding: const EdgeInsets.only(top: MuSpace.x1),
          child: Text.rich(_rich(context, b.spans, hs)),
        );
      case MdCode():
        if (b.lang == 'mu_research_plan') return ResearchPlanCard(b.code);
        return _CodeBlock(code: b.code, lang: b.lang, closed: b.closed);
      case MdTable():
        return _table(context, b, base);
      case MdImage():
        return MuPicture(b.src, alt: b.alt);
      case MdList():
        return _list(context, b, base);
      case MdQuote():
        return Container(
          padding: const EdgeInsets.only(left: MuSpace.x3),
          decoration: BoxDecoration(border: Border(left: BorderSide(color: MuColors.lineStrong))),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            mainAxisSize: MainAxisSize.min,
            children: [
              for (var i = 0; i < b.blocks.length; i++) ...[
                if (i > 0) const SizedBox(height: MuSpace.x2),
                _block(context, b.blocks[i], base.copyWith(color: MuColors.ink2)),
              ],
            ],
          ),
        );
      case MdRule():
        return Divider(height: MuSpace.x4, color: MuColors.lineStrong);
    }
  }

  /// Columns as wide as their text up to a limit; a table wider than the screen scrolls sideways.
  Widget _table(BuildContext context, MdTable t, TextStyle base) => Align(
        alignment: Alignment.centerLeft,
        child: Container(
        decoration: BoxDecoration(borderRadius: MuRadius.rMd, border: Border.all(color: MuColors.lineStrong)),
        clipBehavior: Clip.antiAlias,
        child: SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: Table(
            defaultColumnWidth: const _CellWidth(),
            border: TableBorder(horizontalInside: BorderSide(color: MuColors.line)),
            children: [
              for (final (i, row) in t.rows.indexed)
                TableRow(
                  decoration: i == 0 ? BoxDecoration(color: MuColors.bg2) : null,
                  children: [
                    for (final (k, cell) in row.indexed)
                      Padding(
                        padding: const EdgeInsets.symmetric(horizontal: MuSpace.x3, vertical: MuSpace.x2),
                        child: Text.rich(
                          _rich(context, cell, base.copyWith(fontSize: 14, height: 1.35, fontWeight: i == 0 ? FontWeight.w600 : null)),
                          textAlign: t.right.contains(k) ? TextAlign.right : TextAlign.left,
                        ),
                      ),
                  ],
                ),
            ],
          ),
        ),
      ));

  Widget _list(BuildContext context, MdList l, TextStyle base) {
    final rows = <Widget>[];
    for (var i = 0; i < l.items.length; i++) {
      final it = l.items[i];
      final marker = l.ordered ? '${l.start + i}.' : '•';
      rows.add(
        Padding(
          padding: const EdgeInsets.only(bottom: MuSpace.x1),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SizedBox(
                width: l.ordered ? 28 : 20,
                child: Text(marker, style: base.copyWith(color: MuColors.ink3), textAlign: TextAlign.start),
              ),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Text.rich(_rich(context, it.spans, base)),
                    for (final c in it.children)
                      Padding(padding: const EdgeInsets.only(top: MuSpace.x1), child: _block(context, c, base)),
                  ],
                ),
              ),
            ],
          ),
        ),
      );
    }
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, mainAxisSize: MainAxisSize.min, children: rows);
  }

  TextSpan _rich(BuildContext context, List<MdSpan> spans, TextStyle base) {
    final kids = <InlineSpan>[];
    for (final s in spans) {
      var st = const TextStyle();
      if (s.bold) st = st.copyWith(fontWeight: FontWeight.w700);
      if (s.italic) st = st.copyWith(fontStyle: FontStyle.italic);
      if (s.strike) st = st.copyWith(decoration: TextDecoration.lineThrough);
      if (s.code) {
        st = st.copyWith(
          fontFamily: MuText.mono.fontFamily,
          fontFamilyFallback: MuText.mono.fontFamilyFallback,
          fontSize: (base.fontSize ?? 15) * 0.88,
          backgroundColor: MuColors.bg3,
          color: MuColors.ink1,
        );
      }
      GestureRecognizer? rec;
      final url = s.url;
      if (url != null) {
        st = st.copyWith(color: MuColors.link, decoration: TextDecoration.underline);
        final r = TapGestureRecognizer()..onTap = () => showLink(context, url);
        _recs.add(r);
        rec = r;
      }
      kids.add(TextSpan(text: s.text, style: st, recognizer: rec, semanticsLabel: url != null ? '${s.text}, link' : null));
    }
    return TextSpan(style: base, children: kids);
  }
}

/// Shows where a link really goes (its text can say anything), with Open and Copy.
Future<void> showLink(BuildContext context, String url) {
  final uri = Uri.tryParse(url);
  final web = uri != null && (uri.scheme == 'https' || uri.scheme == 'http') && uri.host.isNotEmpty;
  return showMuSheet<void>(
    context,
    (ctx) => MuSheet(
      title: web ? uri.host : 'Link',
      child: Column(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(MuSpace.x5, MuSpace.x1, MuSpace.x5, MuSpace.x3),
            child: Text(url, style: MuText.bodySmall, maxLines: 6, overflow: TextOverflow.ellipsis),
          ),
          if (web)
            SheetAction(Icons.open_in_new_rounded, 'Open in browser', () async {
              Navigator.pop(ctx);
              var ok = false;
              try {
                ok = await launchUrl(uri, mode: LaunchMode.externalApplication);
              } catch (_) {}
              if (!ok && context.mounted) showMuSnack(context, 'No app on this phone can open the link.', error: true);
            }),
          SheetAction(Icons.copy_rounded, 'Copy link', () {
            Navigator.pop(ctx);
            copyWithToast(context, url, what: 'Link copied');
          }),
        ],
      ),
    ),
  );
}

/// As wide as the longest cell, at most 240 px: longer text wraps.
class _CellWidth extends IntrinsicColumnWidth {
  const _CellWidth();

  @override
  double minIntrinsicWidth(Iterable<RenderBox> cells, double containerWidth) =>
      super.minIntrinsicWidth(cells, containerWidth).clamp(0, 240);

  @override
  double maxIntrinsicWidth(Iterable<RenderBox> cells, double containerWidth) =>
      super.maxIntrinsicWidth(cells, containerWidth).clamp(0, 240);
}

class _CodeBlock extends StatelessWidget {
  const _CodeBlock({required this.code, required this.lang, required this.closed});
  final String code, lang;
  final bool closed;

  @override
  Widget build(BuildContext context) {
    final lines = '\n'.allMatches(code.trimRight()).length + 1;
    return Container(
      decoration: BoxDecoration(
        color: MuColors.bg1,
        borderRadius: MuRadius.rMd,
        border: Border.all(color: MuColors.lineStrong),
      ),
      foregroundDecoration: muEdge(),
      clipBehavior: Clip.antiAlias,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: [
          Container(
            padding: const EdgeInsets.only(left: MuSpace.x3),
            decoration: BoxDecoration(color: MuColors.bg2, border: Border(bottom: BorderSide(color: MuColors.line))),
            child: Row(
              children: [
                ConstrainedBox(constraints: const BoxConstraints(maxWidth: 140), child: MuChip(label: lang.isEmpty ? 'code' : lang, color: MuColors.ink1, fill: MuColors.bg3)),
                const SizedBox(width: MuSpace.x2),
                Text(lines == 1 ? '1 line' : '$lines lines', style: MuText.caption),
                const Spacer(),
                Pressable(
                  semanticLabel: 'Copy code',
                  minSize: const Size(48, 44),
                  radius: MuRadius.sm,
                  onTap: () => copyWithToast(context, code, what: 'Code copied'),
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: MuSpace.x3, vertical: MuSpace.x2),
                    child: Icon(Icons.copy_rounded, size: 16, color: MuColors.ink2),
                  ),
                ),
              ],
            ),
          ),
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.all(MuSpace.x3),
            child: Text(code.isEmpty ? ' ' : code, softWrap: false, style: MuText.mono),
          ),
        ],
      ),
    );
  }
}
