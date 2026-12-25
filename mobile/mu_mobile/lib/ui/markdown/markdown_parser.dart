/// Small, forgiving markdown parser for chat bodies (pure Dart, no Flutter).
///
/// Supports headings, paragraphs, fenced code (also unterminated while streaming), bullet and
/// numbered lists (nested by indentation), block quotes, rules, and inline bold / italic /
/// strike / `code` / links / bare URLs. Anything it does not understand stays literal text; it never throws.
library;

sealed class MdBlock {
  const MdBlock();
}

class MdHeading extends MdBlock {
  const MdHeading(this.level, this.spans);
  final int level;
  final List<MdSpan> spans;
}

class MdParagraph extends MdBlock {
  const MdParagraph(this.spans);
  final List<MdSpan> spans;
}

class MdCode extends MdBlock {
  const MdCode(this.lang, this.code, {this.closed = true});
  final String lang, code;

  /// False while the closing fence has not arrived yet (streaming).
  final bool closed;
}

class MdItem {
  MdItem(this.spans);
  final List<MdSpan> spans;
  final List<MdBlock> children = [];
}

class MdList extends MdBlock {
  const MdList({required this.ordered, required this.start, required this.items});
  final bool ordered;
  final int start;
  final List<MdItem> items;
}

class MdQuote extends MdBlock {
  const MdQuote(this.blocks);
  final List<MdBlock> blocks;
}

/// Rows of cells; the first row is the head. [right]: columns whose text is aligned right.
class MdTable extends MdBlock {
  const MdTable(this.rows, this.right);
  final List<List<List<MdSpan>>> rows;
  final Set<int> right;
}

class MdImage extends MdBlock {
  const MdImage(this.src, this.alt);
  final String src, alt;
}

class MdRule extends MdBlock {
  const MdRule();
}

class MdSpan {
  const MdSpan(
    this.text, {
    this.bold = false,
    this.italic = false,
    this.strike = false,
    this.code = false,
    this.url,
  });
  final String text;
  final bool bold, italic, strike, code;
  final String? url;

  bool sameStyle(MdSpan o) =>
      bold == o.bold && italic == o.italic && strike == o.strike && code == o.code && url == o.url;

  @override
  String toString() => 'MdSpan($text${bold ? ' b' : ''}${italic ? ' i' : ''}${code ? ' code' : ''}${url != null ? ' ->$url' : ''})';
}

List<MdBlock> parseMarkdown(String src) {
  try {
    return _blocks(src.replaceAll('\r\n', '\n').replaceAll('\r', '\n').split('\n'));
  } catch (_) {
    return [MdParagraph([MdSpan(src)])];
  }
}

/// The blocks of a reply that grows while it streams. Text added at the end can only change the last block or join
/// it to the one before, so everything above those two keeps its (identical) blocks and is not parsed again.
class MarkdownStream {
  String _src = '';
  List<int> _starts = const [];
  List<MdBlock> blocks = const [];

  void update(String src) {
    if (src == _src) return;
    final grew = _src.isNotEmpty && src.startsWith(_src) && !src.contains('\r');
    _src = src;
    // Blocks of one source block (a list that switches from bullets to numbers) share a start and stay together.
    final keep = grew ? _starts.indexOf(_starts.lastWhere((s) => s < (_starts.lastOrNull ?? 0), orElse: () => -1)) : -1;
    final from = keep < 0 ? 0 : _starts[keep];
    final starts = <int>[];
    List<MdBlock> tail;
    try {
      final lines = src.substring(from).replaceAll('\r\n', '\n').replaceAll('\r', '\n').split('\n');
      tail = _blocks(lines, starts);
      var line = 0, at = from;
      for (var i = 0; i < starts.length; i++) {
        for (; line < starts[i]; line++) {
          at += lines[line].length + 1;
        }
        starts[i] = at;
      }
    } catch (_) {
      _starts = const [];
      blocks = [MdParagraph([MdSpan(src)])];
      return;
    }
    blocks = [...blocks.take(keep < 0 ? 0 : keep), ...tail];
    _starts = [..._starts.take(keep < 0 ? 0 : keep), ...starts];
  }
}

final _fenceRe = RegExp(r'^ {0,3}(`{3,}|~{3,})\s*([^\s`]*)');
final _headRe = RegExp(r'^ {0,3}(#{1,6})\s+(.*?)(?:\s+#+)?\s*$');
final _ruleRe = RegExp(r'^ {0,3}([-*_])(?:\s*\1){2,}\s*$');
final _quoteRe = RegExp(r'^ {0,3}>');
final _imageRe = RegExp(r'''!\[([^\]]*)\]\(<?([^)>]+?)>?(?:\s+"[^"]*")?\)''');
final _imageLineRe = RegExp(r'^\s*(?:!\[[^\]]*\]\([^)]+\)\s*)+$');
final _tableRuleRe = RegExp(r'^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$');

bool _startsTable(List<String> l, int i) =>
    i + 1 < l.length && l[i].contains('|') && l[i + 1].contains('|') && _tableRuleRe.hasMatch(l[i + 1]);

/// The cells of one table line; `\\|` is a bar inside a cell.
List<String> _cells(String line) {
  var s = line.trim();
  if (s.startsWith('|')) s = s.substring(1);
  if (s.endsWith('|') && !s.endsWith(r'\|')) s = s.substring(0, s.length - 1);
  return [for (final c in s.split(RegExp(r'(?<!\\)\|'))) c.trim().replaceAll(r'\|', '|')];
}

final _listRe = RegExp(r'^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$');

bool _startsBlock(String l) =>
    _fenceRe.hasMatch(l) ||
    _headRe.hasMatch(l) ||
    _ruleRe.hasMatch(l) ||
    _quoteRe.hasMatch(l) ||
    _listRe.hasMatch(l);

class _Li {
  _Li(this.indent, this.ordered, this.number, this.text);

  /// Code blocks and tables that belong to the item.
  final List<MdBlock> blocks = [];
  final int indent;
  final bool ordered;
  final int number;
  String text;
}

/// [starts] receives, for each block, the line it starts on.
List<MdBlock> _blocks(List<String> lines, [List<int>? starts]) {
  final out = <MdBlock>[];
  var i = 0, begun = 0;
  void mark() {
    while (starts != null && starts.length < out.length) {
      starts.add(begun);
    }
  }

  while (i < lines.length) {
    mark();
    begun = i;
    final line = lines[i];
    if (line.trim().isEmpty) {
      i++;
      continue;
    }
    final fence = _fenceRe.firstMatch(line);
    if (fence != null) {
      final marker = fence.group(1)!;
      final ch = marker[0];
      final len = marker.length;
      final lang = fence.group(2) ?? '';
      final close = RegExp('^ {0,3}${RegExp.escape(ch)}{$len,}\\s*\$');
      final body = <String>[];
      var closed = false;
      i++;
      while (i < lines.length) {
        if (close.hasMatch(lines[i])) {
          closed = true;
          i++;
          break;
        }
        body.add(lines[i]);
        i++;
      }
      out.add(MdCode(lang, body.join('\n'), closed: closed));
      continue;
    }
    final head = _headRe.firstMatch(line);
    if (head != null) {
      out.add(MdHeading(head.group(1)!.length, parseInline(head.group(2) ?? '')));
      i++;
      continue;
    }
    if (_ruleRe.hasMatch(line)) {
      out.add(const MdRule());
      i++;
      continue;
    }
    if (_quoteRe.hasMatch(line)) {
      final inner = <String>[];
      while (i < lines.length && _quoteRe.hasMatch(lines[i])) {
        inner.add(lines[i].replaceFirst(RegExp(r'^ {0,3}> ?'), ''));
        i++;
      }
      out.add(MdQuote(_blocks(inner)));
      continue;
    }
    if (_listRe.hasMatch(line)) {
      final items = <_Li>[];
      while (i < lines.length) {
        final l = lines[i];
        final m = _listRe.firstMatch(l);
        if (m != null && !_ruleRe.hasMatch(l)) {
          final marker = m.group(2)!;
          final ordered = marker.length > 1 || RegExp(r'\d').hasMatch(marker);
          final num = ordered ? (int.tryParse(marker.replaceAll(RegExp(r'[^\d]'), '')) ?? 1) : 0;
          items.add(_Li(m.group(1)!.replaceAll('\t', '    ').length, ordered, num, m.group(3) ?? ''));
          i++;
        } else if (l.trim().isEmpty) {
          // A blank line continues the list only when the next line is another item or indented.
          if (i + 1 < lines.length && (_listRe.hasMatch(lines[i + 1]) || lines[i + 1].startsWith('  '))) {
            i++;
          } else {
            break;
          }
        } else if (l.startsWith(' ') && _fenceRe.hasMatch(l.trimLeft())) {
          // Code inside an item: up to its closing fence, without the item's indent.
          final indent = l.length - l.trimLeft().length;
          final open = _fenceRe.firstMatch(l.trimLeft())!;
          final body = <String>[];
          var closed = false;
          i++;
          while (i < lines.length && !closed) {
            final c = lines[i++];
            final t = c.trim();
            closed = t.startsWith(open.group(1)!) && t.replaceAll(open.group(1)![0], '').isEmpty;
            if (!closed) body.add(c.substring((c.length - c.trimLeft().length).clamp(0, indent)));
          }
          items.last.blocks.add(MdCode(open.group(2) ?? '', body.join('\n'), closed: closed));
        } else if (l.startsWith(' ') && items.isNotEmpty && !_startsBlock(l.trimLeft())) {
          items.last.text += ' ${l.trim()}';
          i++;
        } else if (!_startsBlock(l) && items.isNotEmpty && lines[i - 1].trim().isNotEmpty) {
          items.last.text += ' ${l.trim()}'; // lazy continuation
          i++;
        } else {
          break;
        }
      }
      var k = 0;
      while (k < items.length) {
        final (list, next) = _listLevel(items, k, items[k].indent);
        out.add(list);
        k = next > k ? next : k + 1;
      }
      continue;
    }
    if (_startsTable(lines, i)) {
      final head = _cells(line);
      final rule = _cells(lines[i + 1]);
      final rows = [[for (final c in head) parseInline(c)]];
      i += 2;
      while (i < lines.length && lines[i].contains('|') && lines[i].trim().isNotEmpty) {
        final c = _cells(lines[i]);
        // Every row as wide as the head: short ones are filled up, extra cells dropped.
        rows.add([for (var k = 0; k < head.length; k++) k < c.length ? parseInline(c[k]) : const <MdSpan>[]]);
        i++;
      }
      out.add(MdTable(rows, {for (final (k, r) in rule.indexed) if (r.endsWith(':') && !r.startsWith(':')) k}));
      continue;
    }
    if (_imageLineRe.hasMatch(line)) {
      for (final m in _imageRe.allMatches(line)) {
        out.add(MdImage(m.group(2)!.trim(), m.group(1)!));
      }
      i++;
      continue;
    }
    final para = <String>[];
    while (i < lines.length && lines[i].trim().isNotEmpty && (para.isEmpty || !(_startsBlock(lines[i]) || _startsTable(lines, i) || _imageLineRe.hasMatch(lines[i])))) {
      para.add(lines[i].trim());
      i++;
    }
    out.add(MdParagraph(parseInline(para.join('\n'))));
  }
  mark();
  return out;
}

(MdList, int) _listLevel(List<_Li> a, int i, int base) {
  final ordered = a[i].ordered;
  final start = a[i].number;
  final items = <MdItem>[];
  while (i < a.length) {
    final li = a[i];
    if (li.indent < base) break;
    if (li.indent < base + 2 && li.ordered != ordered) break; // bullets -> numbers starts a new list
    if (li.indent >= base + 2 && items.isNotEmpty) {
      final (sub, j) = _listLevel(a, i, li.indent);
      items.last.children.add(sub);
      i = j > i ? j : i + 1;
      continue;
    }
    items.add(MdItem(parseInline(li.text))..children.addAll(li.blocks));
    i++;
  }
  return (MdList(ordered: ordered, start: start, items: items), i);
}

// ---------------------------------------------------------------------------
// inline
// ---------------------------------------------------------------------------

/// Beyond this length emphasis is not parsed (keeps pathological lines linear).
const int kMaxInlineParse = 20000;

List<MdSpan> parseInline(String s) {
  if (s.isEmpty) return const [];
  if (s.length > kMaxInlineParse) return [MdSpan(s)];
  final out = <MdSpan>[];
  try {
    _inline(s, const _St(), out);
  } catch (_) {
    return [MdSpan(s)];
  }
  // Merge neighbours with the same style.
  final merged = <MdSpan>[];
  for (final sp in out) {
    if (sp.text.isEmpty) continue;
    if (merged.isNotEmpty && merged.last.sameStyle(sp) && !sp.code) {
      final l = merged.removeLast();
      merged.add(MdSpan(l.text + sp.text,
          bold: l.bold, italic: l.italic, strike: l.strike, code: l.code, url: l.url));
    } else {
      merged.add(sp);
    }
  }
  return merged;
}

class _St {
  const _St({this.bold = false, this.italic = false, this.strike = false, this.url});
  final bool bold, italic, strike;
  final String? url;
  _St copy({bool? bold, bool? italic, bool? strike, String? url}) => _St(
        bold: bold ?? this.bold,
        italic: italic ?? this.italic,
        strike: strike ?? this.strike,
        url: url ?? this.url,
      );
}

bool _isWs(String c) => c == ' ' || c == '\n' || c == '\t';
bool _isAlnum(String c) => RegExp(r'[A-Za-z0-9]').hasMatch(c);

void _inline(String s, _St st, List<MdSpan> out) {
  final buf = StringBuffer();
  void flush() {
    if (buf.isEmpty) return;
    out.add(MdSpan(buf.toString(), bold: st.bold, italic: st.italic, strike: st.strike, url: st.url));
    buf.clear();
  }

  var i = 0;
  while (i < s.length) {
    final c = s[i];
    if (c == '\\' && i + 1 < s.length && RegExp(r'[\\`*_{}\[\]()#+\-.!~>|]').hasMatch(s[i + 1])) {
      buf.write(s[i + 1]);
      i += 2;
      continue;
    }
    if (c == '`') {
      var n = 1;
      while (i + n < s.length && s[i + n] == '`') {
        n++;
      }
      final fence = '`' * n;
      final end = s.indexOf(fence, i + n);
      if (end > i + n - 1 && end != -1) {
        var code = s.substring(i + n, end);
        if (code.length > 1 && code.startsWith(' ') && code.endsWith(' ')) code = code.substring(1, code.length - 1);
        flush();
        out.add(MdSpan(code, code: true, url: st.url, bold: st.bold, italic: st.italic));
        i = end + n;
        continue;
      }
      buf.write(fence);
      i += n;
      continue;
    }
    if (c == '[') {
      final close = _matchBracket(s, i);
      if (close != -1 && close + 1 < s.length && s[close + 1] == '(') {
        final paren = s.indexOf(')', close + 2);
        if (paren != -1) {
          final url = s.substring(close + 2, paren).trim().split(RegExp(r'\s+')).first;
          if (url.isNotEmpty) {
            flush();
            _inline(s.substring(i + 1, close), st.copy(url: url), out);
            i = paren + 1;
            continue;
          }
        }
      }
    }
    if ((c == 'h') && st.url == null && (s.startsWith('http://', i) || s.startsWith('https://', i)) && (i == 0 || !_isAlnum(s[i - 1]))) {
      var j = i;
      while (j < s.length && !_isWs(s[j]) && s[j] != '<' && s[j] != '>') {
        j++;
      }
      while (j > i && '.,;:!?)]}\'"'.contains(s[j - 1])) {
        j--;
      }
      final url = s.substring(i, j);
      flush();
      out.add(MdSpan(url, bold: st.bold, italic: st.italic, strike: st.strike, url: url));
      i = j;
      continue;
    }
    if (c == '*' || c == '_' || c == '~') {
      var run = 1;
      while (i + run < s.length && s[i + run] == c) {
        run++;
      }
      final n = c == '~' ? (run >= 2 ? 2 : 0) : (run >= 3 ? 3 : run);
      final afterOk = i + run < s.length && !_isWs(s[i + run]);
      final beforeOk = c != '_' || i == 0 || !_isAlnum(s[i - 1]);
      if (n > 0 && afterOk && beforeOk) {
        final close = _findClose(s, i + run, c, n);
        if (close != -1) {
          flush();
          final inner = s.substring(i + (run - n) + n, close);
          final prefix = c * (run - n);
          if (prefix.isNotEmpty) buf.write(prefix);
          flush();
          final next = switch ((c, n)) {
            ('~', _) => st.copy(strike: true),
            (_, 1) => st.copy(italic: true),
            (_, 2) => st.copy(bold: true),
            _ => st.copy(bold: true, italic: true),
          };
          _inline(inner, next, out);
          i = close + n;
          continue;
        }
      }
      buf.write(c * run);
      i += run;
      continue;
    }
    buf.write(c);
    i++;
  }
  flush();
}

int _matchBracket(String s, int open) {
  var depth = 0;
  for (var j = open; j < s.length; j++) {
    if (s[j] == '\\') {
      j++;
    } else if (s[j] == '[') {
      depth++;
    } else if (s[j] == ']') {
      depth--;
      if (depth == 0) return j;
    }
  }
  return -1;
}

/// Index of the closing run of exactly [n] delimiters [ch] at or after [from], or -1.
int _findClose(String s, int from, String ch, int n) {
  var j = from;
  while (j < s.length) {
    final c = s[j];
    if (c == '\\') {
      j += 2;
      continue;
    }
    if (c == '`') {
      var k = 1;
      while (j + k < s.length && s[j + k] == '`') {
        k++;
      }
      final end = s.indexOf('`' * k, j + k);
      j = end == -1 ? j + k : end + k;
      continue;
    }
    if (c == ch) {
      var k = 1;
      while (j + k < s.length && s[j + k] == ch) {
        k++;
      }
      final prevWs = j > from ? _isWs(s[j - 1]) : true;
      final nextAlnum = j + k < s.length && _isAlnum(s[j + k]);
      if (k == n && !prevWs && !(ch == '_' && nextAlnum)) return j;
      j += k;
      continue;
    }
    j++;
  }
  return -1;
}
