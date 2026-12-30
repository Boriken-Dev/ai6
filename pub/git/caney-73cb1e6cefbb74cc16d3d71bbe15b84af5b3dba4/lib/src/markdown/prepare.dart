// What a block's nodes become before they are drawn: the app's words made links, no more links than can be laid out, a huge
// table made lines of words, and a long list, quote or table cut into stretches that are built where they are seen.
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show mapEquals;
import 'package:markdown/markdown.dart' as md;

import 'calls.dart';

/// The most links one block has to press. Those after are words with their address: each link is a stop for the keys
/// and a node for a screen reader, and thousands take seconds to lay out.
const mostLinks = 500;

/// A table of more cells than this is written as lines of text: each cell of a table is measured before any is drawn,
/// which takes seconds in a table of thousands.
const mostCells = 2000;

/// A list, a quote or the lines of a table of more than [_first] items or paragraphs are cut into stretches: one of that
/// many, then of [_stretch].
const _first = 75, _stretch = 50;

/// A table counts as one item for this many of its cells.
const _cellsAsOne = 20;

/// What stands above a stretch: the space between blocks, between the items of a loose or a tight list, or none.
enum Above {
  block,
  loose,
  tight,
  none;

  /// The space, where [gap] is the one between blocks.
  double space(double gap) => switch (this) {
    block || loose => gap,
    tight => gap / 4,
    none => 0,
  };
}

/// A block as it is drawn, or a stretch of a long one.
class Slice {
  Slice(this.node, this.above);

  final md.Node node;
  final Above above;
}

const blockTags = {
  'p', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'pre', 'blockquote', //
  'ul', 'ol', 'table', 'hr', 'section', 'li', 'lines', 'html',
};

final _leading = RegExp(r'^\n+');

/// [node] as the HTML it is shown as. The parser puts a line break before one that follows another block.
md.Text htmlText(md.Node node) =>
    md.Text(node.textContent.replaceFirst(_leading, '').trimRight());

/// [block] as it is drawn: with [words] made links, in stretches where it is long.
List<Slice> prepare(
  md.Node block, {
  required List<MarkdownWords> words,
  required bool lineBreaks,
}) {
  var read = block;
  // Words with no element around them at the top of the text are HTML, shown as it is.
  if (read is! md.Element) {
    final html = htmlText(read);
    final linker = _Linker(words, lineBreaks: true);
    final linked = linker.within([html]);
    read = linker.made == 0 ? html : md.Element('html', linked);
  } else if (words.isNotEmpty) {
    read = _Linker(words, lineBreaks: lineBreaks).element(read);
  }
  return [
    for (final (seam, node) in _Cutter().cut(fewLinks(_lines(read))))
      if (node != null)
        Slice(
          node,
          seam == null
              ? Above.block
              : seam.quoted
              ? Above.none
              : seam.space,
        ),
  ];
}

md.Element _copy(md.Element of, List<md.Node>? children) =>
    md.Element(of.tag, children)..attributes.addAll(of.attributes);

/// Makes the words of a block that [words] know into links, at most [mostLinks] of them.
class _Linker {
  _Linker(this.words, {required this.lineBreaks});

  final List<MarkdownWords> words;
  final bool lineBreaks;
  int made = 0;

  md.Element element(md.Element node) {
    final children = node.children;
    // Code blocks and footnote numbers are left as they are, and the words of a link are its own.
    if (children == null ||
        node.tag == 'pre' ||
        node.tag == 'a' ||
        node.attributes['class'] == 'footnote-ref') {
      return node;
    }
    if (node.tag == 'code') return _code(node) ?? node;
    final read = within(
      children,
      html: node.tag == 'blockquote' || node.tag == 'section',
    );
    return identical(read, children) ? node : _copy(node, read);
  }

  /// [nodes] with their words linked, the same list where none is. With [html], words that have no element are a block of
  /// HTML, which stays one.
  List<md.Node> within(List<md.Node> nodes, {bool html = false}) {
    final read = <md.Node>[];
    var changed = false;
    final text = <md.Node>[];
    void flush() {
      if (text.isEmpty) return;
      final found = _text(
        text.map((node) => node.textContent).join(),
        keepLines: html || lineBreaks,
      );
      if (found == null) {
        read.addAll(text);
      } else {
        changed = true;
        if (html) {
          read.add(md.Element('html', found));
        } else {
          read.addAll(found);
        }
      }
      text.clear();
    }

    for (final node in nodes) {
      if (node is! md.Element) {
        text.add(node);
        continue;
      }
      flush();
      final element = this.element(node);
      changed = changed || !identical(element, node);
      read.add(element);
    }
    flush();
    return changed ? read : nodes;
  }

  /// [text] as words and links, null where nothing in it is linked.
  List<md.Node>? _text(String text, {required bool keepLines}) {
    if (!keepLines) text = joinedLines(text);
    final next = List<Iterator<Match>?>.filled(words.length, null);
    final done = List.filled(words.length, false);
    final read = <md.Node>[];
    var at = 0;
    while (made < mostLinks) {
      (Match, String)? first;
      for (final (i, each) in words.indexed) {
        if (each.asCode || done[i]) continue;
        var found = next[i];
        // A search goes on from where it was, unless what was linked since reaches past its match.
        if (found == null || found.current.start < at) {
          found = each.pattern.allMatches(text, at).iterator;
          if (!found.moveNext()) {
            done[i] = true;
            continue;
          }
          next[i] = found;
        }
        String? address;
        while (true) {
          final match = found.current;
          if (match.end > match.start) address = each.address(match);
          if (address != null) break;
          if (!found.moveNext()) {
            done[i] = true;
            break;
          }
        }
        if (address == null) continue;
        if (first == null || found.current.start < first.$1.start) {
          first = (found.current, address);
        }
      }
      if (first == null) break;
      final (match, address) = first;
      if (match.start > at) read.add(md.Text(text.substring(at, match.start)));
      read.add(_own(address, [md.Text(match[0]!)]));
      at = match.end;
    }
    if (read.isEmpty) return null;
    if (at < text.length) read.add(md.Text(text.substring(at)));
    return read;
  }

  md.Element? _code(md.Element code) {
    if (made >= mostLinks) return null;
    final text = code.textContent;
    for (final each in words) {
      if (!each.asCode) continue;
      final match = each.pattern.matchAsPrefix(text);
      if (match == null || match.end != text.length || text.isEmpty) continue;
      final address = each.address(match);
      if (address != null) return _own(address, [code]);
    }
    return null;
  }

  /// A link of the app's own, which its address is trusted for.
  md.Element _own(String address, List<md.Node> children) {
    made++;
    return md.Element('a', children)
      ..attributes['href'] = address
      ..attributes['data-own'] = '';
  }
}

/// [text] with each line break, and the spaces and tabs around it, one space. Not by a pattern, which takes quadratic time
/// over a long run of spaces.
String joinedLines(String text) {
  if (!text.contains('\n')) return text;
  final lines = text.split('\n');
  bool blank(String line, int at) => line[at] == ' ' || line[at] == '\t';
  for (final (i, line) in lines.indexed) {
    var from = 0, to = line.length;
    while (i > 0 && from < to && blank(line, from)) {
      from++;
    }
    while (i < lines.length - 1 && to > from && blank(line, to - 1)) {
      to--;
    }
    lines[i] = line.substring(from, to);
  }
  return lines.join(' ');
}

/// [block] with no more than [mostLinks] links in it, the ones after written as their words, and their address where it is
/// not the app's. The same object where it has no more.
md.Node fewLinks(md.Node block) {
  var links = 0;
  List<md.Node> within(md.Node node) {
    if (node is! md.Element) return [node];
    final children = node.children;
    // A footnote's number is no link to press.
    if (children == null || node.attributes['class'] == 'footnote-ref') {
      return [node];
    }
    final over = node.tag == 'a' && ++links > mostLinks;
    var changed = false;
    final read = <md.Node>[];
    for (final child in children) {
      final found = within(child);
      changed = changed || found.length != 1 || !identical(found.single, child);
      read.addAll(found);
    }
    if (over) {
      return [
        ...read,
        if (node.attributes['data-own'] == null)
          md.Text(' <${node.attributes['href'] ?? ''}>'),
      ];
    }
    if (!changed) return [node];
    return [_copy(node, read)];
  }

  return within(block).firstOrNull ?? md.Text('');
}

/// The rows of the table [node]: whether each is of its head, and its cells.
List<(bool, List<md.Element>)> tableRows(md.Element node) => [
  for (final section in node.children ?? const <md.Node>[])
    if (section is md.Element)
      for (final row in section.children ?? const <md.Node>[])
        if (row is md.Element)
          (
            section.tag == 'thead',
            [
              for (final cell in row.children ?? const <md.Node>[])
                if (cell is md.Element) cell,
            ],
          ),
];

/// [node] with each table of more than [mostCells] cells in it written as lines: the words of a row with ` | ` between
/// its cells, an address after the words of each link.
md.Node _lines(md.Node node) {
  if (node is! md.Element) return node;
  final children = node.children;
  if (children == null) return node;
  if (node.tag == 'table') {
    final rows = tableRows(node);
    final columns = rows.fold(
      0,
      (most, row) => row.$2.length > most ? row.$2.length : most,
    );
    if (rows.length * columns <= mostCells) return node;
    return md.Element('lines', [
      for (final (_, cells) in rows)
        md.Element('line', [
          for (final (i, cell) in cells.indexed) ...[
            if (i > 0) md.Text(' | '),
            ..._plain(cell),
          ],
        ]),
    ]);
  }
  var changed = false;
  final read = <md.Node>[];
  for (final child in children) {
    final found = _lines(child);
    changed = changed || !identical(found, child);
    read.add(found);
  }
  return changed ? _copy(node, read) : node;
}

/// What [node] says as words, the app's own links kept.
List<md.Node> _plain(md.Node node) {
  if (node is! md.Element) return [md.Text(node.textContent)];
  if (node.tag == 'br') return [md.Text(' ')];
  if (node.tag == 'img') return [md.Text(node.attributes['alt'] ?? '')];
  if (node.tag == 'a' && node.attributes['data-own'] != null) return [node];
  return [
    for (final child in node.children ?? const <md.Node>[]) ..._plain(child),
    if (node.tag == 'a') md.Text(' <${node.attributes['href'] ?? ''}>'),
  ];
}

/// Where one stretch ends and the next starts.
class _Seam {
  /// As between the two things it parts.
  Above space = Above.block;

  /// The space is within a quote, whose bar goes through it.
  bool quoted = false;
}

/// What of a node is in one stretch, and the seam before it. The first of a node has no seam, and is null where the
/// first stretch ends before the node.
typedef _Part = (_Seam?, md.Node?);

/// Cuts a block where the count of what is before reaches a mark. So a thing's stretch depends on what comes before it
/// alone, and nothing that is there moves to another as the text grows at its end.
class _Cutter {
  var _count = 0;
  var _mark = _first;

  /// [node] in its parts: itself where no stretch starts in it.
  List<_Part> cut(md.Node node) {
    if (node is! md.Element) return _whole(node, 1);
    return switch (node.tag) {
      'ul' || 'ol' => _list(node),
      'blockquote' => _quote(node),
      'section' => _section(node),
      'lines' => _copies(node, Above.none),
      'table' => _whole(node, _cells(node)),
      _ => _whole(node, 1),
    };
  }

  /// A node that is not cut.
  List<_Part> _whole(md.Node node, int units) {
    final seam = _count < _mark ? null : _Seam();
    if (seam != null) _mark = _count + _stretch;
    _count += units;
    return seam == null ? [(null, node)] : [(null, null), (seam, node)];
  }

  static int _cells(md.Element table) {
    final rows = tableRows(table);
    final columns = rows.fold(0, (most, row) => math.max(most, row.$2.length));
    return math.max(1, (rows.length * columns / _cellsAsOne).ceil());
  }

  /// The parts of [of], whose [children] are in parts already: a stretch that starts in it ends one copy of it and
  /// starts another. [space] is between two of its children.
  List<_Part> _gather(md.Element of, List<List<_Part>> children, Above space) {
    final parts = <_Part>[];
    _Seam? seam;
    var group = <md.Node>[];
    void end() => parts.add((seam, group.isEmpty ? null : _copy(of, group)));
    for (final child in children) {
      for (final (i, (next, node)) in child.indexed) {
        if (next != null) {
          // Where a stretch starts between two children, not within one, the space is theirs.
          if (i == 1 && child.first.$2 == null && group.isNotEmpty) {
            next.space = space;
          }
          end();
          seam = next;
          group = [];
        }
        if (node != null) group.add(node);
      }
    }
    end();
    return parts;
  }

  List<_Part> _copies(md.Element node, Above space) {
    final parts = _gather(node, [
      for (final child in node.children ?? const <md.Node>[]) cut(child),
    ], space);
    return parts.length == 1 ? [(null, node)] : parts;
  }

  /// The space at a seam is within the innermost quote that it parts, so that the bars of all of them go through it.
  List<_Part> _quote(md.Element node) {
    final parts = _copies(node, Above.block);
    var started = false;
    for (final (seam, part) in parts) {
      if (part is! md.Element) continue;
      if (started && seam != null && !seam.quoted) {
        part.attributes['data-joined'] = seam.space.name;
        seam.quoted = true;
      }
      started = true;
    }
    return parts;
  }

  /// The footnotes, whose rule is above the first stretch of them alone.
  List<_Part> _section(md.Element node) {
    final parts = _copies(node, Above.block);
    for (final (seam, part) in parts) {
      if (seam != null && part is md.Element) {
        part.attributes['data-joined'] = '1';
      }
    }
    return parts;
  }

  /// A list. Where it is cut, each item carries its number, and each stretch what the whole list's items are drawn by:
  /// the digits of its widest number and whether it is loose.
  List<_Part> _list(md.Element node) {
    final items = [
      for (final child in node.children ?? const <md.Node>[])
        if (child is md.Element) child,
    ];
    final start = int.tryParse(node.attributes['start'] ?? '') ?? 1;
    final loose = items.any(isLoose);
    final parts = _gather(node, [
      for (final (i, item) in items.indexed) _item(item, start + i),
    ], loose ? Above.loose : Above.tight);
    if (parts.length == 1) return [(null, node)];
    for (final (_, part) in parts) {
      if (part is md.Element) {
        part.attributes.addAll({
          'data-digits': '${'${start + items.length - 1}'.length}',
          'data-loose': loose ? '1' : '0',
        });
      }
    }
    return parts;
  }

  /// The item of a list with the [number]; one that a stretch starts in goes on in an item with no marker.
  List<_Part> _item(md.Element item, int number) {
    final before = _count;
    final children = <List<_Part>>[];
    // Words with no element of their own count as one, wherever they are in it.
    var worded = false;
    for (final child in item.children ?? const <md.Node>[]) {
      if (child is md.Element && blockTags.contains(child.tag)) {
        children.add(cut(child));
      } else {
        children.add(worded ? [(null, child)] : _whole(child, 1));
        worded = true;
      }
    }
    final parts = _count == before
        ? _whole(item, 1)
        : _gather(item, children, Above.block);
    var first = true;
    final numbered = <_Part>[];
    for (final (seam, part) in parts) {
      if (part is! md.Element) {
        numbered.add((seam, part));
        continue;
      }
      numbered.add((
        seam,
        md.Element('li', part.children)
          ..attributes.addAll({
            if (first) ...item.attributes else 'data-continued': '1',
            'data-number': '$number',
          }),
      ));
      first = false;
    }
    return numbered;
  }
}

/// Whether an item of a list has paragraphs, which sets the whole list apart.
bool isLoose(md.Element item) =>
    item.children?.any((c) => c is md.Element && c.tag == 'p') ?? false;

/// Whether [a] and [b] are drawn alike.
bool sameNode(md.Node a, md.Node b) {
  if (identical(a, b)) return true;
  if (a is md.Element) {
    if (b is! md.Element ||
        a.tag != b.tag ||
        !mapEquals(a.attributes, b.attributes)) {
      return false;
    }
    final first = a.children, second = b.children;
    if (first == null || second == null) return first == second;
    if (first.length != second.length) return false;
    for (var i = 0; i < first.length; i++) {
      if (!sameNode(first[i], second[i])) return false;
    }
    return true;
  }
  return b is! md.Element && a.textContent == b.textContent;
}
