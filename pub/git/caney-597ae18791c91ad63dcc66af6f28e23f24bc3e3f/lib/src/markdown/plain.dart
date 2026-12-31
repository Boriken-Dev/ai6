import 'package:markdown/markdown.dart' as md;
import 'package:material_ui/material_ui.dart';

import 'growing.dart';
import 'inline.dart';

/// The words [text] shows, a block to a line and a table's cells by tab: for a notice, a copy, a reading aloud. No marks
/// of Markdown are left, code is as it is, and a picture is its words. [showHidden] as `MarkdownView`'s.
String plainMarkdown(String text, {bool showHidden = true}) {
  final lines = <String>[];
  String words(List<md.Node> nodes, {bool literal = false, bool code = false}) {
    final inline = Inline(
      lineBreaks: literal,
      showHidden: showHidden,
      inlineCode: (style) => style,
      link: (style) => style,
      pictureWord: '',
      footnoteWord: (number) => '$number',
    )..read(nodes, const TextStyle());
    final said = [
      for (final run in inline.runs)
        for (final piece in run.pieces) piece.text,
    ].join();
    // The indent of code is part of it.
    return code ? said : said.trim();
  }

  void add(List<md.Node> nodes, {bool item = false}) {
    var run = <md.Node>[];
    void flush() {
      if (run.isEmpty) return;
      final said = words(
        run,
        literal: !item && run.length == 1 && run.single is! md.Element,
      );
      if (said.isNotEmpty) lines.add(said);
      run = [];
    }

    for (final node in nodes) {
      if (node is! md.Element) {
        // A block of HTML stands alone.
        if (!item) flush();
        run.add(node);
        if (!item) flush();
        continue;
      }
      final children = node.children ?? const <md.Node>[];
      switch (node.tag) {
        case 'pre':
          flush();
          final code = node.textContent;
          final shown = code.endsWith('\n')
              ? code.substring(0, code.length - 1)
              : code;
          lines.add(
            words([md.Element.text('code', shown)], literal: true, code: true),
          );
        case 'p' || 'h1' || 'h2' || 'h3' || 'h4' || 'h5' || 'h6':
          flush();
          final said = words(children);
          if (said.isNotEmpty) lines.add(said);
        case 'tr':
          flush();
          lines.add(
            [
              for (final cell in children)
                if (cell is md.Element) words(cell.children ?? const []),
            ].join('\t'),
          );
        case 'ul' ||
            'ol' ||
            'li' ||
            'blockquote' ||
            'table' ||
            'thead' ||
            'tbody' ||
            'section':
          flush();
          add(children, item: node.tag == 'li');
        case 'hr':
          flush();
        default:
          run.add(node);
      }
    }
    flush();
  }

  final document = GrowingDocument()..update(text);
  add(document.blocks);
  return lines.join('\n');
}
