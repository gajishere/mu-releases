import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/ui/markdown/markdown_parser.dart';

String plain(List<MdSpan> s) => s.map((e) => e.text).join();

/// The whole structure as text, to compare two parses.
String dump(List<MdBlock> l) => l.map((b) => switch (b) {
      MdParagraph() => 'p${b.spans}',
      MdHeading() => 'h${b.level}${b.spans}',
      MdCode() => 'c${b.lang}|${b.code}|${b.closed}',
      MdList() => 'l${b.ordered}${b.start}[${b.items.map((i) => '${i.spans}${dump(i.children)}').join(';')}]',
      MdQuote() => 'q(${dump(b.blocks)})',
      MdRule() => 'r',
      MdTable() => 't${b.rows.map((r) => r.map(plain).join('|')).join('/')}${b.right}',
      MdImage() => 'i${b.src}|${b.alt}',
    }).join('\n');

void main() {
  test('a streamed reply ends up the same as parsing it whole, at every step', () {
    const src = '# Title\n\nHello **bold** and\nmore\n- one\n- two\n  - deep\n\n- three\n1. first\n2) second\n\n   tail of two\n\n'
        '> quote\n> - inner\n\n***\n\n```rust\nfn a() {}\n\n- not a list\n```\nafter [link](https://a.b)\n---\n~~~\nx\n~~~\n\n\n1. one\n\n2. two\nlazy\n# End\n* * *\n* a\nlast\n\n'
        'text\n| a | b |\n|---|--:|\n| 1 | 2 |\n| x \\| y |\nafter\n\n![pic](a b.png)\n\n- item\n\n    ```sh\n    ls\n      -l\n    ```\n- next\n\nend';
    for (final step in [1, 2, 3, 7, 40]) {
      final s = MarkdownStream();
      for (var n = step; n < src.length + step; n += step) {
        final part = src.substring(0, n > src.length ? src.length : n);
        s.update(part);
        expect(dump(s.blocks), dump(parseMarkdown(part)), reason: 'step $step, after ${part.length} characters');
      }
    }
  });

  test('tables, pictures and code inside a list', () {
    expect(dump(parseMarkdown('| a | b |\n|---|--:|\n| 1 | 2 | 3 |\n| x \\| y |')), 'ta|b/1|2/x | y|{1}');
    expect(dump(parseMarkdown('a | b\nnot a table')), startsWith('p'));
    expect(dump(parseMarkdown('see\n![cat](C:/x/my cat.png)')), endsWith('iC:/x/my cat.png|cat'));
    expect(dump(parseMarkdown('![a](x.png "A title")')), 'ix.png|a');
    final list = parseMarkdown('1. run\n\n    ```sh\n    ls\n      -l\n    ```\n2. done').single as MdList;
    expect(list.items.length, 2);
    final code = list.items.first.children.single as MdCode;
    expect((code.lang, code.code, code.closed), ('sh', 'ls\n  -l', true));
  });

  test('while a reply grows the finished blocks are kept; a different or Windows text is parsed whole', () {
    final s = MarkdownStream()..update('one\n\ntwo\n\nthree\n\nfo');
    final before = s.blocks;
    s.update('one\n\ntwo\n\nthree\n\nfour');
    expect(identical(s.blocks[0], before[0]) && identical(s.blocks[1], before[1]), isTrue);
    s.update('other');
    expect(dump(s.blocks), dump(parseMarkdown('other')));
    s.update('a\r\n\r\nb');
    s.update('a\r\n\r\nb\r\n\r\n- c');
    expect(dump(s.blocks), dump(parseMarkdown('a\n\nb\n\n- c')));
  });

  test('headings and paragraphs', () {
    final b = parseMarkdown('# Title\n\nHello **bold** and *it* and `code`.\nsecond line');
    expect(b[0], isA<MdHeading>());
    expect((b[0] as MdHeading).level, 1);
    final p = b[1] as MdParagraph;
    expect(plain(p.spans), 'Hello bold and it and code.\nsecond line');
    expect(p.spans.firstWhere((s) => s.bold).text, 'bold');
    expect(p.spans.firstWhere((s) => s.italic).text, 'it');
    expect(p.spans.firstWhere((s) => s.code).text, 'code');
  });

  test('closed fenced code keeps content and language', () {
    final b = parseMarkdown('before\n```rust\nfn main() {}\n// **not bold**\n```\nafter');
    final c = b.whereType<MdCode>().single;
    expect(c.lang, 'rust');
    expect(c.code, 'fn main() {}\n// **not bold**');
    expect(c.closed, isTrue);
    expect(b.last, isA<MdParagraph>());
  });

  test('unterminated fence while streaming is code, not an exception', () {
    final b = parseMarkdown('text\n```bash\ncargo test\nrunning 3 te');
    final c = b.whereType<MdCode>().single;
    expect(c.closed, isFalse);
    expect(c.code, 'cargo test\nrunning 3 te');
  });

  test('longer closing fence and ~~~ fences', () {
    final b = parseMarkdown('~~~\na\n~~~~\nx');
    expect(b.whereType<MdCode>().single.code, 'a');
  });

  test('bullet and numbered lists, nested by indentation', () {
    final b = parseMarkdown('- one\n- two\n  - nested a\n  - nested b\n    - deep\n- three\n\n1. first\n2. second');
    final l = b[0] as MdList;
    expect(l.ordered, isFalse);
    expect(l.items.length, 3);
    expect(plain(l.items[1].spans), 'two');
    final nested = l.items[1].children.single as MdList;
    expect(nested.items.length, 2);
    expect((nested.items[1].children.single as MdList).items.single.spans.first.text, 'deep');
    final n = b[1] as MdList;
    expect(n.ordered, isTrue);
    expect(n.items.length, 2);
  });

  test('list continuation lines join the item', () {
    final l = parseMarkdown('- item one\n  continues here\n- item two').first as MdList;
    expect(plain(l.items.first.spans), 'item one continues here');
  });

  test('block quote', () {
    final q = parseMarkdown('> quoted **x**\n> more').single as MdQuote;
    expect(q.blocks.single, isA<MdParagraph>());
  });

  test('links, bare urls and escapes', () {
    final spans = parseInline('see [docs](https://a.b/c) and https://x.y/z. Also \\*not italic\\*');
    final links = spans.where((s) => s.url != null).toList();
    expect(links.length, 2);
    expect(links[0].url, 'https://a.b/c');
    expect(links[0].text, 'docs');
    expect(links[1].url, 'https://x.y/z'); // trailing dot stripped
    expect(plain(spans), contains('*not italic*'));
  });

  test('unterminated emphasis stays literal', () {
    expect(plain(parseInline('2 * 3 * 4 and **oops')), '2 * 3 * 4 and **oops');
    expect(plain(parseInline('snake_case_name and `open')), 'snake_case_name and `open');
  });

  test('very long single line is handled without exploding', () {
    final long = 'word ' * 20000;
    final sw = Stopwatch()..start();
    final b = parseMarkdown(long);
    expect(b.single, isA<MdParagraph>());
    expect(sw.elapsedMilliseconds, lessThan(2000));
    final unbroken = 'a' * 100000;
    expect(plain((parseMarkdown(unbroken).single as MdParagraph).spans).length, 100000);
    final stars = '*a' * 5000;
    expect(() => parseMarkdown(stars), returnsNormally);
  });

  test('empty and whitespace-only input', () {
    expect(parseMarkdown(''), isEmpty);
    expect(parseMarkdown('  \n \n'), isEmpty);
  });

  test('rule and heading levels', () {
    final b = parseMarkdown('### Three\n---\ntext');
    expect((b[0] as MdHeading).level, 3);
    expect(b[1], isA<MdRule>());
  });
}
