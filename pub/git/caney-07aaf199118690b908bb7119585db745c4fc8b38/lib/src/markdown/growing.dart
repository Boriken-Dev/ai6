// A text that grows is read from its last block on: the blocks that nothing written after them can change are read once.
import 'dart:collection';
import 'dart:convert';

import 'package:markdown/markdown.dart' as md;

/// The most characters of addresses and titles that link references put into one document, charged in the order of the
/// text: a long address used many times would make the document many times its text.
const mostExpanded = 100000;

/// Blocks of the text, from one that starts after a blank line up to the next such one.
class MarkdownPart {
  MarkdownPart._(
    this.start,
    this.end,
    this.blocks, {
    required this.asked,
    required this._mentions,
    required this._refs,
    required this._numbers,
    required this._notes,
    required this._spentBefore,
    required this._charged,
    required this._refused,
  });

  /// Where it is in the text.
  final int start, end;

  /// Its blocks, without the footnote definitions at the top of the text: those are drawn at the end.
  final List<md.Node> blocks;

  /// The labels its text looked for among the link references, found or not.
  final Set<String> asked;

  /// The footnote labels its text writes and the ones it refers to, in lower case, the second in the order of their
  /// first use, with the numbers they are drawn with.
  final Set<String> _mentions;
  final List<String> _refs;
  final List<int> _numbers;

  /// The footnotes it defines at the top, each with its label.
  final List<(String, md.Element)> _notes;

  /// What the parts before it put into the document by reference, what it puts, and whether one did not fit.
  int _spentBefore;
  final int _charged;
  final bool _refused;
}

/// The parsed form of a text given to [update] again and again.
class GrowingDocument {
  String _text = '';
  bool _holding = false;

  /// The text that was read.
  String get text => _text;

  /// Whether a link reference at the end of the text waits for its line to end.
  bool get holding => _holding;

  /// All but the last are closed: what is written after them changes nothing in them but where a link reference or a
  /// footnote leads.
  final List<MarkdownPart> parts = [];

  /// What the closed parts define, the first of each label: the link references, and the footnote labels by their lower
  /// case. And the same of the open part.
  final _links = <String, md.LinkReference>{};
  Map<String, md.LinkReference> _openLinks = {};
  final _names = <String, String>{};
  Map<String, String> _openNames = {};

  /// The footnotes of the closed parts, each with where its part starts, and those of the open one.
  final _notes = <String, (int, md.Element)>{};
  Map<String, md.Element> _openNotes = {};

  /// The number of each footnote referred to, by its label: through the closed parts, then the open one.
  final _numbers = <String, int>{};
  Map<String, int> _openNumbers = {};

  /// What the closed parts put into the document by reference.
  int _spent = 0;

  md.Element? _footnotes;

  /// How many parts were read since the document was made, and how many characters the last [update] read.
  int partsRead = 0, lastRead = 0;

  /// All the blocks, the footnotes that are referred to last.
  List<md.Node> get blocks => [
    for (final part in parts) ...part.blocks,
    ?_footnotes,
  ];

  /// The footnotes that are referred to, as a section of the text; null with none.
  md.Element? get footnotes => _footnotes;

  /// Reads [text]: from the start of the open part where it begins with the text before it, else from its start. With
  /// [growing], more is to come: a link reference whose line has not ended is not used yet, as its address may go on.
  void update(String text, {bool growing = false}) {
    if (text == _text && (growing || !_holding)) return;
    if (!text.startsWith(_text)) _clear();
    _text = text;
    try {
      _readOn(growing);
    } on Object {
      // A text the parser cannot read is shown as it is.
      _clear();
      partsRead++;
      parts.add(
        MarkdownPart._(
          0,
          text.length,
          [
            md.Element('p', [md.Text(text)]),
          ],
          asked: {},
          mentions: {},
          refs: [],
          numbers: [],
          notes: [],
          spentBefore: 0,
          charged: 0,
          refused: false,
        ),
      );
    }
  }

  void _clear() {
    parts.clear();
    _links.clear();
    _openLinks = {};
    _names.clear();
    _openNames = {};
    _notes.clear();
    _openNotes = {};
    _numbers.clear();
    _openNumbers = {};
    _spent = 0;
    _footnotes = null;
    _holding = false;
  }

  /// Reads the text from the start of the last part, which is open.
  void _readOn(bool growing) {
    final text = _text;
    final start = parts.isEmpty ? 0 : parts.removeLast().start;
    lastRead = text.length - start;

    // The blocks of what is read anew, which say what it defines.
    final links = _References(_links);
    final names = _Footnotes();
    final document = _Document(links, names);
    final lines = _linesOf(text, start);
    final read = <_Read>[];
    for (var from = 0, at = start; ;) {
      links.defined = [];
      names.defined = [];
      final blocks = document.readPart(_Window(lines, from), text.length);
      final next = document.next;
      read.add(
        _Read(
          at,
          next?.start ?? text.length,
          blocks,
          links.defined,
          names.defined,
        ),
      );
      if (next == null) break;
      from = next.index;
      at = next.start;
    }
    _holding = false;
    if (growing && !text.endsWith('\n')) _hold(read.last, links.own);

    final changedLinks = _takeLinks(read, links.own);
    final changedNames = _takeNames(read);
    if (changedLinks.isNotEmpty || changedNames.isNotEmpty) {
      _readAgain(changedLinks, changedNames);
    }

    // The words of the new parts, which a later definition can be for, so they come after all the blocks.
    links.own = _openLinks;
    _openNumbers = {};
    _openNotes = {};
    var spent = _spent;
    for (final (i, each) in read.indexed) {
      final open = i == read.length - 1;
      var part = _finish(document, each.start, each.end, each.blocks, spent);
      final numbers = open ? _openNumbers : _numbers;
      for (final label in part._refs) {
        if (_numbers[label] == null) {
          numbers.putIfAbsent(
            label,
            () => _numbers.length + _openNumbers.length + 1,
          );
        }
      }
      part = _numbered(part);
      parts.add(part);
      if (open) {
        for (final (label, node) in part._notes) {
          if (!_notes.containsKey(label)) {
            _openNotes.putIfAbsent(label, () => node);
          }
        }
      } else {
        spent += part._charged;
        _keepNotes(part);
      }
    }
    _spent = spent;
    _gather();
  }

  /// Takes out of [last]'s definitions one that is new and ends the text with its address.
  void _hold(_Read last, Map<String, md.LinkReference> own) {
    final tail = _text.trimRight();
    bool unended(String address) => [address, '<$address>'].any((written) {
      if (!tail.endsWith(written)) return false;
      var at = tail.length - written.length;
      // Back over the space before it, and the marks of the quotes it is in.
      while (at > 0 && ' \t\r\n>'.contains(tail[at - 1])) {
        at--;
      }
      return at >= 2 && tail.startsWith(']:', at - 2);
    });
    for (final label in [...last.links]) {
      if (_openLinks.containsKey(label) || !unended(own[label]!.destination)) {
        continue;
      }
      own.remove(label);
      last.links.remove(label);
      _holding = true;
    }
  }

  /// Keeps what [read] defines, and gives the labels that lead elsewhere than they did.
  Set<String> _takeLinks(List<_Read> read, Map<String, md.LinkReference> own) {
    final before = {
      for (final label in {..._openLinks.keys, ...own.keys})
        label: _links[label] ?? _openLinks[label],
    };
    for (final each in read.take(read.length - 1)) {
      for (final label in each.links) {
        _links.putIfAbsent(label, () => own[label]!);
      }
    }
    _openLinks = {
      for (final label in read.last.links)
        if (!_links.containsKey(label)) label: own[label]!,
    };
    return {
      for (final MapEntry(:key, :value) in before.entries)
        if (!_same(value, _links[key] ?? _openLinks[key])) key,
    };
  }

  /// The same for footnote labels.
  Set<String> _takeNames(List<_Read> read) {
    final before = {
      for (final label in {
        ..._openNames.keys,
        for (final each in read)
          for (final name in each.names) name.toLowerCase(),
      })
        label: _names[label] ?? _openNames[label],
    };
    for (final each in read.take(read.length - 1)) {
      for (final name in each.names) {
        _names.putIfAbsent(name.toLowerCase(), () => name);
      }
    }
    _openNames = {};
    for (final name in read.last.names) {
      final label = name.toLowerCase();
      if (!_names.containsKey(label)) _openNames.putIfAbsent(label, () => name);
    }
    return {
      for (final MapEntry(:key, :value) in before.entries)
        if (value != (_names[key] ?? _openNames[key])) key,
    };
  }

  /// Reads again the closed parts that a changed definition is for.
  void _readAgain(Set<String> links, Set<String> names) {
    var spent = 0;
    for (var i = 0; i < parts.length; i++) {
      var part = parts[i];
      if (part.asked.any(links.contains) ||
          part._mentions.any(names.contains) ||
          spent != part._spentBefore &&
              (part._refused || spent + part._charged > mostExpanded)) {
        final references = _References(_links)..own = _openLinks;
        final document = _Document(references, _Footnotes());
        final blocks = document.readAll(_linesOf(_text, part.start, part.end));
        lastRead += part.end - part.start;
        part = parts[i] = _finish(
          document,
          part.start,
          part.end,
          blocks,
          spent,
        );
        _keepNotes(part);
      } else {
        part._spentBefore = spent;
      }
      spent += part._charged;
    }
    _spent = spent;
    _numbers.clear();
    for (final part in parts) {
      for (final label in part._refs) {
        _numbers.putIfAbsent(label, () => _numbers.length + 1);
      }
    }
    for (var i = 0; i < parts.length; i++) {
      final part = _numbered(parts[i]);
      if (identical(part, parts[i])) continue;
      parts[i] = part;
      _keepNotes(part);
    }
  }

  /// Reads the words in [blocks], whose references come after [spentBefore] characters of them.
  MarkdownPart _finish(
    _Document document,
    int start,
    int end,
    List<md.Node> blocks,
    int spentBefore,
  ) {
    final mentions = <String>{};
    _mentioned(blocks, mentions);
    var reader = document;
    var names = document.footnoteReferences;
    if (mentions.isNotEmpty) {
      // The parser keeps what it first finds among the footnotes: a part that writes one is read with its own.
      names = _Footnotes();
      reader = _Document(document.linkReferences, names);
      for (final label in mentions) {
        final name = _names[label] ?? _openNames[label];
        if (name != null) names.seed(name);
      }
    }
    names.refs = [];
    final links = document.linkReferences..begin(spentBefore);
    reader.readInline(blocks);
    final kept = <md.Node>[];
    final notes = <(String, md.Element)>[];
    for (final node in blocks) {
      if (node is md.Element &&
          node.tag == 'li' &&
          node.footnoteLabel != null) {
        notes.add((node.footnoteLabel!, node));
      } else {
        kept.add(node);
      }
    }
    partsRead++;
    return MarkdownPart._(
      start,
      end,
      kept,
      asked: links.asked,
      mentions: mentions,
      refs: names.refs,
      numbers: [for (var i = 0; i < names.refs.length; i++) i + 1],
      notes: notes,
      spentBefore: spentBefore,
      charged: links.charged,
      refused: links.refused,
    );
  }

  /// [part] with its footnotes drawn by their numbers in the whole document.
  MarkdownPart _numbered(MarkdownPart part) {
    final numbers = [
      for (final label in part._refs)
        _numbers[label] ?? _openNumbers[label] ?? 0,
    ];
    var right = true;
    for (var i = 0; i < numbers.length; i++) {
      right = right && numbers[i] == part._numbers[i];
    }
    if (right) return part;
    md.Node node(md.Node node) => _renumbered(
      node,
      (label) => _numbers[label] ?? _openNumbers[label] ?? 0,
    );
    return MarkdownPart._(
      part.start,
      part.end,
      [for (final block in part.blocks) node(block)],
      asked: part.asked,
      mentions: part._mentions,
      refs: part._refs,
      numbers: numbers,
      notes: [
        for (final (label, note) in part._notes)
          (label, node(note) as md.Element),
      ],
      spentBefore: part._spentBefore,
      charged: part._charged,
      refused: part._refused,
    );
  }

  /// Keeps the footnotes a closed part defines: the first of a label stays.
  void _keepNotes(MarkdownPart part) {
    final first = <String>{};
    for (final (label, node) in part._notes) {
      if (!first.add(label)) continue;
      final kept = _notes[label];
      if (kept == null || kept.$1 == part.start) {
        _notes[label] = (part.start, node);
      }
    }
  }

  /// The section of the footnotes referred to, in the order of their numbers; the same one while its items are.
  void _gather() {
    final items = <md.Node>[];
    for (final label in _numbers.keys.followedBy(_openNumbers.keys)) {
      final name = _names[label] ?? _openNames[label];
      final note = _notes[name]?.$2 ?? _openNotes[name];
      if (note != null) items.add(note);
    }
    if (items.isEmpty) {
      _footnotes = null;
      return;
    }
    final before =
        (_footnotes?.children?.single as md.Element?)?.children ?? const [];
    var same = before.length == items.length;
    for (var i = 0; same && i < items.length; i++) {
      same = identical(before[i], items[i]);
    }
    if (same) return;
    _footnotes = md.Element('section', [md.Element('ol', items)])
      ..attributes['class'] = 'footnotes';
  }
}

/// A footnote's label where a text writes one.
final _mention = RegExp(r'\[\^\s*([^\]\[\s]+)');

/// Adds to [mentions] the footnote labels written in the words of [nodes].
void _mentioned(List<md.Node> nodes, Set<String> mentions) {
  for (final node in nodes) {
    if (node is md.UnparsedContent) {
      for (final match in _mention.allMatches(node.textContent)) {
        mentions.add(match[1]!.toLowerCase());
      }
    } else if (node is md.Element && node.children != null) {
      _mentioned(node.children!, mentions);
    }
  }
}

/// [node] with each footnote number as [number] has it for its label, the same object where all are right.
md.Node _renumbered(md.Node node, int Function(String label) number) {
  if (node is! md.Element || node.children == null) return node;
  if (node.tag == 'sup' && node.attributes['class'] == 'footnote-ref') {
    final link = node.children!.single as md.Element;
    final label = Uri.decodeComponent(
      link.attributes['href']!.substring('#fn-'.length),
    ).toLowerCase();
    final shown = '${number(label)}';
    if (link.textContent == shown) return node;
    return md.Element('sup', [
      md.Element.text('a', shown)..attributes.addAll(link.attributes),
    ])..attributes.addAll(node.attributes);
  }
  var changed = false;
  final read = <md.Node>[];
  for (final child in node.children!) {
    final found = _renumbered(child, number);
    changed = changed || !identical(found, child);
    read.add(found);
  }
  if (!changed) return node;
  return md.Element(node.tag, read)
    ..attributes.addAll(node.attributes)
    ..footnoteLabel = node.footnoteLabel;
}

bool _same(md.LinkReference? a, md.LinkReference? b) =>
    a?.destination == b?.destination && a?.title == b?.title;

/// The blocks of a part whose words are not read yet, and the labels it is the first to define.
class _Read {
  _Read(this.start, this.end, this.blocks, this.links, this.names);

  final int start, end;
  final List<md.Node> blocks;
  final List<String> links, names;
}

/// A line of the text itself, not one the parser made for what is inside a block.
class _Line extends md.Line {
  _Line(super.content, this.index, this.start);

  final int index;
  final int start;
  int get end => start + content.length;
}

/// The lines of [text] from [start] to [end].
List<_Line> _linesOf(String text, int start, [int? end]) {
  final lines = <_Line>[];
  for (final content in LineSplitter.split(text.substring(start, end))) {
    final line = _Line(content, lines.length, start);
    lines.add(line);
    start = line.end + (text.startsWith('\r\n', line.end) ? 2 : 1);
  }
  return lines;
}

/// The lines of [all] from [from] on, up to where a part ends, which shortens it. No line is copied.
class _Window extends ListBase<md.Line> {
  _Window(this.all, this.from) : length = all.length - from;

  final List<_Line> all;
  final int from;

  @override
  int length;

  @override
  md.Line operator [](int index) =>
      all[from + RangeError.checkValidIndex(index, this, null, length)];

  @override
  void operator []=(int index, md.Line value) =>
      throw UnsupportedError('the lines of a text are not written');
}

/// A document that tells where a part of the text ends, which link references its text looks for and which footnotes it
/// refers to.
class _Document extends md.Document {
  _Document(_References references, _Footnotes footnotes)
    : this._(references, footnotes, _PartSyntax());

  _Document._(this.linkReferences, this.footnoteReferences, this._part)
    : super(
        blockSyntaxes: [_part],
        inlineSyntaxes: [_MarkSyntax(), _DriveSyntax()],
        extensionSet: md.ExtensionSet.gitHubFlavored,
        encodeHtml: false,
      );

  @override
  // ignore: overridden_fields
  final _References linkReferences;
  @override
  // ignore: overridden_fields
  final _Footnotes footnoteReferences;
  final _PartSyntax _part;

  /// Where the part after the last one read starts, null at the end of the text.
  _Line? get next => _part.next;

  /// The blocks of the first part of [lines], their text not read yet; [end] is where the text ends.
  List<md.Node> readPart(_Window lines, int end) {
    _part
      ..lines = lines
      ..end = end
      ..next = null;
    return readAll(lines);
  }

  /// The blocks of [lines], their text not read yet.
  List<md.Node> readAll(List<md.Line> lines) =>
      md.BlockParser(lines, this).parseLines();

  /// Reads the text in [nodes].
  void readInline(List<md.Node> nodes) {
    for (var i = 0; i < nodes.length; i++) {
      final node = nodes[i];
      if (node is md.UnparsedContent) {
        final inline = parseInline(node.textContent);
        nodes.replaceRange(i, i + 1, inline);
        i += inline.length - 1;
      } else if (node is md.Element && node.children != null) {
        readInline(node.children!);
      }
    }
  }
}

/// A footnote's mark, read by itself: read in place it closes the bracket of a link whose text holds it, and takes a
/// mark right after it for its label. One with an address or a label of its own after it is a link, and is left.
class _MarkSyntax extends md.InlineSyntax {
  _MarkSyntax() : super(r'!?\[\^[^\]\[`<\\]*\](?!\(|\[(?!\^))');

  @override
  bool tryMatch(md.InlineParser parser, [int? startMatchPos]) {
    final at = startMatchPos ?? parser.pos;
    final match = pattern.matchAsPrefix(parser.source, at);
    // One that is all there is to read is read in place.
    if (match == null || match[0] == parser.source) return false;
    final read = parser.document.parseInline(match[0]!);
    // Nothing defines it: it is read with what follows it.
    if (!read.any((node) => node is md.Element && node.tag == 'sup')) {
      return false;
    }
    parser.writeText();
    read.forEach(parser.addNode);
    parser.consume(match[0]!.length);
    return true;
  }

  // [tryMatch] does it all.
  @override
  bool onMatch(md.InlineParser parser, Match match) => false;
}

/// Links, with each backslash of a path kept that has a drive letter or begins with `\\server`: Markdown's escape would
/// make `C:\a\.b` `C:\a.b`.
class _DriveSyntax extends md.LinkSyntax {
  static final _path = RegExp(r'^(?:[A-Za-z]:[\\/]|\\\\[A-Za-z0-9])');

  /// A link's destination in the text that begins with exactly two backslashes. The parser gives one of them.
  static final _server = RegExp(r'\]\(\s*<?\\\\(?=[A-Za-z0-9])');

  bool _atServer = false;

  @override
  Iterable<md.Node>? close(
    md.InlineParser parser,
    covariant md.SimpleDelimiter opener,
    md.Delimiter? closer, {
    String? tag,
    required List<md.Node> Function() getChildren,
  }) {
    _atServer = _server.matchAsPrefix(parser.source, parser.pos) != null;
    return super.close(
      parser,
      opener,
      closer,
      tag: tag,
      getChildren: getChildren,
    );
  }

  @override
  md.Node createNode(
    String destination,
    String? title, {
    required List<md.Node> Function() getChildren,
  }) {
    final written = _atServer && destination.startsWith(r'\')
        ? '\\$destination'
        : destination;
    _atServer = false;
    return super.createNode(
      _path.hasMatch(written) ? written.replaceAll(r'\', r'\\') : written,
      title,
      getChildren: getChildren,
    );
  }
}

/// The link references: those of [base], and [own]. What is taken from them is counted against [mostExpanded].
class _References extends MapBase<String, md.LinkReference> {
  _References(this.base);

  final Map<String, md.LinkReference> base;
  Map<String, md.LinkReference> own = {};

  /// The labels added to [own].
  List<String> defined = [];

  Set<String> asked = {};
  int _spentBefore = 0, charged = 0;
  bool refused = false;

  /// Counts from here for a part that comes after [spentBefore] characters.
  void begin(int spentBefore) {
    _spentBefore = spentBefore;
    asked = {};
    charged = 0;
    refused = false;
  }

  @override
  md.LinkReference? operator [](Object? key) {
    if (key is String) asked.add(key);
    final found = base[key] ?? own[key];
    if (found == null) return null;
    final cost = found.destination.length + (found.title?.length ?? 0);
    if (_spentBefore + charged + cost > mostExpanded) {
      refused = true;
      return null;
    }
    charged += cost;
    return found;
  }

  @override
  bool containsKey(Object? key) =>
      base.containsKey(key) || own.containsKey(key);

  /// A definition, which the first of a label is: it is not counted.
  @override
  md.LinkReference putIfAbsent(
    String key,
    md.LinkReference Function() ifAbsent,
  ) =>
      base[key] ??
      own.putIfAbsent(key, () {
        defined.add(key);
        return ifAbsent();
      });

  @override
  void operator []=(String key, md.LinkReference value) => own[key] = value;
  @override
  Iterable<String> get keys => base.keys.followedBy(own.keys);
  @override
  void clear() => own.clear();
  @override
  md.LinkReference? remove(Object? key) => own.remove(key);
}

/// The footnote labels the parser knows, with how often each is referred to.
class _Footnotes extends MapBase<String, int> {
  final _counts = <String, int>{};

  /// The labels defined, and those referred to in lower case, each in the order met.
  List<String> defined = [];
  List<String> refs = [];
  final _referred = <String>{};

  /// A label that is defined elsewhere.
  void seed(String name) => _counts[name] = 0;

  @override
  int? operator [](Object? key) => _counts[key];

  @override
  void operator []=(String key, int value) {
    _counts[key] = value;
    // The parser writes 0 where one is defined, and a count where one is referred to.
    if (value == 0) {
      defined.add(key);
    } else {
      final label = key.toLowerCase();
      if (refs.isEmpty) _referred.clear();
      if (_referred.add(label)) refs.add(label);
    }
  }

  @override
  Iterable<String> get keys => _counts.keys;
  @override
  bool containsKey(Object? key) => _counts.containsKey(key);
  @override
  void clear() => _counts.clear();
  @override
  int? remove(Object? key) => _counts.remove(key);
}

/// Ends a part before a block of the text itself (not one inside a list or a quote) that follows a blank line, by taking
/// the rest of the lines away. The parser asks about a line that follows a blank one only when what came before has ended
/// there: a block that goes on across blank lines (a list, a fence, an HTML block) takes such a line without asking. So
/// what the parser made of the lines before it depends on them and on this line alone.
class _PartSyntax extends md.BlockSyntax {
  _Window? lines;
  int end = 0;
  _Line? next;

  // A footnote asks the patterns alone whether a line ends it.
  static final _never = RegExp(r'(?!)');

  @override
  RegExp get pattern => _never;

  @override
  bool canParse(md.BlockParser parser) {
    final lines = this.lines;
    if (lines == null || !identical(parser.lines, lines)) return false;
    final line = parser.current as _Line;
    final at = line.index - lines.from;
    // The last line of the text can still become another, such as an item that goes on with the list before it.
    return at > 0 &&
        !line.isBlankLine &&
        lines[at - 1].isBlankLine &&
        line.end != end;
  }

  @override
  md.Node? parse(md.BlockParser parser) {
    final line = next = parser.current as _Line;
    lines!.length = line.index - lines!.from;
    return null;
  }
}
