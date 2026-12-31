// A Markdown file, drawn: its headings to jump by, a section to open at, and search over its blocks.
import 'dart:async';
import 'dart:math' as math;

import 'package:caney_core/text.dart';
import 'package:markdown/markdown.dart' as md;
import 'package:material_ui/material_ui.dart';

import '../code/colours.dart';
import '../markdown/view.dart';
import '../shell/copy.dart';
import '../shell/open_address.dart';
import '../shell/shell_words.dart';
import '../shell/tool_button.dart';
import 'find.dart';
import 'find_marks.dart';
import 'parts.dart';

/// The most code units of a text that is drawn as Markdown: it is all read before any of it is shown.
const mostMarkdown = 512 * 1024;

/// A shorter text has all its blocks built, so that a selection keeps what scrolls away.
const _built = 32 * 1024;

/// [text] drawn as Markdown. It scrolls itself.
class MarkdownPreview extends StatefulWidget {
  const MarkdownPreview({
    super.key,
    required this.text,
    required this.find,
    required this.tools,
    this.section,
  });

  final String text;
  final FindController find;
  final ValueNotifier<List<Widget>> tools;

  /// The heading to open at, by its anchor or its title.
  final String? section;

  @override
  State<MarkdownPreview> createState() => _MarkdownPreviewState();
}

typedef _Heading = ({int block, int level, String title, String anchor});

/// The elements whose words are apart from those beside them.
const _apart = {
  'p', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'pre', 'blockquote', 'li', //
  'ul', 'ol', 'table', 'tr', 'td', 'th', 'br', 'hr', 'section',
};

/// The words [node] is drawn with, as search counts them.
String _words(md.Node node) {
  final out = StringBuffer();
  void walk(md.Node node, bool code) {
    if (node is! md.Element) {
      final text = node.textContent;
      out.write(code ? text : text.replaceAll('\n', ' '));
      return;
    }
    if (node.tag == 'img') return out.write(node.attributes['alt'] ?? '');
    final apart = _apart.contains(node.tag);
    if (apart) out.write('\n');
    for (final child in node.children ?? const <md.Node>[]) {
      walk(child, code || node.tag == 'pre');
    }
    if (apart) out.write('\n');
  }

  walk(node, false);
  return showHidden(out.toString());
}

final _notAnchor = RegExp(r'[^\p{L}\p{N}\p{M} _-]', unicode: true);

/// A heading's anchor as GitHub makes it.
String _anchorOf(String title) =>
    title.toLowerCase().replaceAll(_notAnchor, '').replaceAll(' ', '-');

class _MarkdownPreviewState extends State<MarkdownPreview> {
  final _scroll = ScrollController();
  final _list = GlobalKey(debugLabel: 'markdown blocks');
  final _center = GlobalKey(debugLabel: 'markdown anchor');
  final _keys = <int, GlobalKey>{};
  late final _search = ListFind(
    length: () => _blocks.length,
    text: (block) => _words(_blocks[block].node),
    reveal: _reveal,
  );

  var _blocks = const <ReadBlock>[];

  /// The block the list is laid out from.
  var _anchor = 0;

  /// The headings, and the text they were read from.
  List<_Heading> _headings = const [];
  String? _headed;

  @override
  void initState() {
    super.initState();
    widget.find.attach(_search);
    _after(() {
      _take();
      _goTo(widget.section);
    });
  }

  @override
  void didUpdateWidget(MarkdownPreview old) {
    super.didUpdateWidget(old);
    if (old.find != widget.find) {
      old.find.detach(_search);
      widget.find.attach(_search);
    }
    if (old.text != widget.text) {
      final grew = widget.text.startsWith(old.text);
      if (!grew) {
        _keys.clear();
        _anchor = 0;
      }
      _after(() {
        _take();
        _search.changed(grew ? math.max(0, _blocks.length - 2) : 0);
      });
    }
    if (old.section != widget.section) {
      _after(() => _goTo(widget.section));
    }
  }

  @override
  void dispose() {
    widget.find.detach(_search);
    _search.dispose();
    _scroll.dispose();
    super.dispose();
  }

  void _after(VoidCallback then) {
    WidgetsBinding.instance
      ..addPostFrameCallback((_) {
        if (mounted) then();
      })
      ..ensureVisualUpdate();
  }

  /// Reads the headings of what is drawn, offers the buttons and has a search look at it.
  void _take() {
    _readHeadings();
    _search.changed();
    widget.tools.value = [
      if (_headings.isNotEmpty)
        Builder(
          builder: (context) => ToolMenu(
            icon: Icons.toc,
            tooltip: ShellWords.of(context).viewContents,
            items: () {
              _readHeadings();
              return [
                for (final heading in _headings)
                  ShellMenuItem(
                    label: '${'    ' * (heading.level - 1)}${heading.title}',
                    semanticsLabel: heading.title,
                    onPressed: () => _jump(heading.block),
                  ),
              ];
            },
          ),
        ),
      Builder(
        builder: (context) => ToolButton(
          icon: Icons.copy,
          tooltip: ShellWords.of(context).viewCopyAll,
          onPressed: () => unawaited(copyAndSay(context, widget.text)),
        ),
      ),
    ];
  }

  void _readHeadings() {
    if (identical(_headed, widget.text)) return;
    _headed = widget.text;
    final found = <_Heading>[];
    final seen = <String, int>{};
    for (final (i, block) in _blocks.indexed) {
      final node = block.node;
      if (node is! md.Element ||
          node.tag.length != 2 ||
          node.tag[0] != 'h' ||
          node.tag == 'hr') {
        continue;
      }
      final title = _words(node).trim().replaceAll(RegExp(r'\s+'), ' ');
      final base = _anchorOf(title);
      final times = seen[base] ?? 0;
      seen[base] = times + 1;
      found.add((
        block: i,
        level: int.parse(node.tag[1]),
        title: title,
        anchor: times == 0 ? base : '$base-$times',
      ));
    }
    _headings = found;
  }

  /// Goes to the heading with the anchor or the title [section]; nowhere where there is none.
  void _goTo(String? section) {
    if (section == null || section.isEmpty) return;
    _readHeadings();
    var wanted = section.startsWith('#') ? section.substring(1) : section;
    try {
      wanted = Uri.decodeComponent(wanted);
    } on ArgumentError {
      // Not an address's way of writing: taken as it is.
    }
    final lower = wanted.toLowerCase();
    for (final matches in <bool Function(_Heading)>[
      (heading) => heading.anchor == lower,
      (heading) => heading.title.toLowerCase() == lower,
    ]) {
      final found = _headings.where(matches).firstOrNull;
      if (found != null) return _jump(found.block);
    }
  }

  /// Lays the list out from [block], at the top of the view.
  void _jump(int block) {
    setState(() => _anchor = block);
    if (_scroll.hasClients) _scroll.position.correctPixels(0);
    _after(() {
      if (!_scroll.hasClients) return;
      _scroll.jumpTo(0);
      _after(_atFoot);
    });
  }

  /// No room is left under the last block while there are blocks above to fill it.
  void _atFoot() {
    final last = _keys[_blocks.length - 1]?.currentContext?.findRenderObject();
    final list = _list.currentContext?.findRenderObject();
    if (last is! RenderBox || list is! RenderBox || !_scroll.hasClients) return;
    final gap =
        list.size.height -
        _padding -
        last.localToGlobal(Offset(0, last.size.height), ancestor: list).dy;
    if (gap < .5) return;
    final position = _scroll.position;
    _scroll.jumpTo(math.max(position.minScrollExtent, position.pixels - gap));
  }

  /// A block that is built brings its match into view by itself; to another the list goes first.
  void _reveal(int block, int nth) {
    if (_keys[block]?.currentContext == null) _jump(block);
  }

  void _follow(BuildContext context, String address, String label) {
    if (address.startsWith('#')) return _goTo(address);
    unawaited(openAddressText(context, address, mail: true));
  }

  static const _padding = 16.0;

  Widget _block(int i) {
    final block = _blocks[i];
    return Padding(
      key: _keys[i] ??= GlobalKey(debugLabel: 'markdown block $i'),
      padding: EdgeInsets.fromLTRB(
        _padding,
        i == 0 ? _padding : 0,
        _padding,
        i == _blocks.length - 1 ? _padding : 0,
      ),
      child: ListenableBuilder(
        listenable: _search,
        builder: (context, child) => FindMarked(
          query: _search.query,
          current: _search.currentIn(i),
          reveal: _search.shows,
          child: child!,
        ),
        child: block.block,
      ),
    );
  }

  @override
  Widget build(BuildContext context) => ScrollKeys(
    controller: _scroll,
    toStart: () => _jump(0),
    toEnd: () => _jump(math.max(0, _blocks.length - 1)),
    child: MarkdownBlocks(
      widget.text,
      code: codeColours(),
      followsAlso: (address) => address.startsWith('#'),
      onLink: _follow,
      setOut: (blocks) {
        _blocks = blocks;
        final anchor = math.min(_anchor, math.max(0, blocks.length - 1));
        return Scrollbar(
          controller: _scroll,
          notificationPredicate: (note) => note.depth == 0,
          child: ScrollConfiguration(
            behavior: ScrollConfiguration.of(context)
                .copyWith(scrollbars: false),
            child: CustomScrollView(
              key: _list,
              controller: _scroll,
              center: _center,
              scrollCacheExtent: widget.text.length <= _built
                  ? const ScrollCacheExtent.pixels(1e9)
                  : null,
              slivers: [
                SliverList.builder(
                  itemCount: anchor,
                  itemBuilder: (context, i) => _block(anchor - 1 - i),
                ),
                SliverList.builder(
                  key: _center,
                  itemCount: blocks.length - anchor,
                  itemBuilder: (context, i) => _block(anchor + i),
                ),
              ],
            ),
          ),
        );
      },
    ),
  );
}
