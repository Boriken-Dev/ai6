import 'package:flutter/foundation.dart' show listEquals;
import 'package:markdown/markdown.dart' as md;
import 'package:material_ui/material_ui.dart';

import '../selected_lines.dart';
import '../shell/selectable_text_area.dart';
import 'blocks.dart';
import 'calls.dart';
import 'paced.dart';
import 'prepare.dart';
import 'scope.dart';
import 'style.dart';

/// What [MarkdownView] and [SliverMarkdown] are both given, and how each sets out the blocks.
abstract class _Reader extends StatefulWidget {
  const _Reader(
    this.text, {
    super.key,
    this.onLink,
    this.followsAlso,
    this.onFile,
    this.onNetworkFile,
    this.opensLinks = true,
    this.picture,
    this.code,
    this.words = const [],
    this.lineBreaks = false,
    this.showHidden = true,
    this.copyCode = true,
    this.selectableText = true,
    this.style,
  });

  final String text;

  /// Called in the click or key that presses a link whose address is `http`, `https`, `mailto`, one [followsAlso] takes,
  /// or one of [words]. Null, and for every other address: the whole address is shown, to be copied, and to be opened
  /// where it is `http`, `https` or `mailto`.
  final MarkdownLinkPress? onLink;

  /// What else than `http`, `https` and `mailto` [onLink] is called for. Never `javascript:`, `vbscript:`, `data:`,
  /// `file:` or an address with a user name, whatever it answers.
  final bool Function(String address)? followsAlso;

  /// Called in the click or key that presses a link to a file of this computer: `file:` with no host or `localhost`, a
  /// path with a drive letter, or a relative path with a backslash. Never a path to another computer
  /// ([onNetworkFile]). Null: such a link is
  /// as any other the app does not take.
  final MarkdownFilePress? onFile;

  /// Called in the click or key that presses a link to a file of another computer, with its path as `\\server\share\...`:
  /// `file:` with a host, or a path that begins with two backslashes. Even a look at such a path may sign the person in
  /// at that computer: show it, and touch it only at the person's word. Null, or with [opensLinks] false: the address is
  /// shown.
  final MarkdownFilePress? onNetworkFile;

  /// False: an address of the text is shown and copied, and never opened, by any press: opened, it could carry off what a
  /// stranger had written into it. [onLink] is then called only for [words] and for what [followsAlso] takes, which is
  /// asked about `http`, `https` and `mailto` too.
  final bool opensLinks;

  /// Draws a picture, by the app's leave. Null, or null answered: the picture's words.
  final MarkdownPicture? picture;

  /// Colours a code block, `codeColours()` of `package:caney/code.dart` for one. The same function, not one made at each
  /// build: a change of it builds every block again.
  final MarkdownCode? code;

  /// The app's words that become links. The same objects at each build, as [code].
  final List<MarkdownWords> words;

  /// A line break inside a paragraph stays one, rather than a space.
  final bool lineBreaks;

  /// Characters that are not seen, or turn what is around them, are written `<U+XXXX>`.
  final bool showHidden;

  /// A code block has a button that copies it.
  final bool copyCode;

  /// False: no text of it is selected.
  final bool selectableText;

  /// Over the theme's [MarkdownStyle].
  final MarkdownStyle? style;

  Widget _setOut(List<_Entry> blocks, double gap);

  @override
  State<_Reader> createState() => _ReaderState();
}

class _ReaderState extends State<_Reader> {
  late final _reading = _Reading(() {
    if (mounted) setState(() {});
  })..read(widget.text);

  /// Tells this reader's places of scrolling from another's, holding nothing.
  final _place = Object();

  @override
  void didUpdateWidget(_Reader old) {
    super.didUpdateWidget(old);
    _reading.read(widget.text);
  }

  @override
  void dispose() {
    _reading.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final blocks = _reading.entries(widget.words, widget.lineBreaks);
    final gap = Sheet.of(context, widget.style).gap;
    return ReaderScope(
      style: widget.style,
      words: widget.words,
      lineBreaks: widget.lineBreaks,
      showHidden: widget.showHidden,
      copyCode: widget.copyCode,
      picture: widget.picture,
      code: widget.code,
      onLink: widget.onLink,
      followsAlso: widget.followsAlso,
      onFile: widget.onFile,
      onNetworkFile: widget.onNetworkFile,
      opensLinks: widget.opensLinks,
      place: _place,
      child: widget._setOut(blocks, gap),
    );
  }
}

/// Draws a Markdown [text] (GitHub's). Nothing in it is fetched, and nothing opens without a person's press.
///
/// A text that begins with the one before it keeps its blocks: only the last one, and what it could change, is read and
/// built again. While there is much to read at each change, not every change is read; the last one is.
class MarkdownView extends _Reader {
  const MarkdownView(
    super.text, {
    super.key,
    super.onLink,
    super.followsAlso,
    super.onFile,
    super.onNetworkFile,
    super.opensLinks,
    super.picture,
    super.code,
    super.words,
    super.lineBreaks,
    super.showHidden,
    super.copyCode,
    super.selectableText,
    this.scrolls = false,
    this.controller,
    this.padding = EdgeInsets.zero,
    super.style,
  });

  /// A list of its own, which builds only what is in view.
  final bool scrolls;

  /// With [scrolls].
  final ScrollController? controller;
  final EdgeInsetsGeometry padding;

  /// The blocks of one repaint boundary, as a change in one block paints all that are painted with it.
  static const _together = 32;

  @override
  Widget _setOut(List<_Entry> blocks, double gap) {
    Widget spaced(int i) => Padding(
      key: blocks[i].block.key,
      padding: EdgeInsets.only(top: i == 0 ? 0 : blocks[i].space(gap)),
      child: blocks[i].block,
    );
    final content = scrolls
        ? ListView.builder(
            controller: controller,
            padding: padding,
            itemCount: blocks.length,
            itemBuilder: (_, i) => spaced(i),
          )
        : Padding(
            padding: padding,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                for (var at = 0; at < blocks.length; at += _together)
                  RepaintBoundary(
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        for (
                          var i = at;
                          i < blocks.length && i < at + _together;
                          i++
                        )
                          spaced(i),
                      ],
                    ),
                  ),
              ],
            ),
          );
    if (!selectableText) {
      // Off in a selection of the app's own too.
      return PartText(
        selectable: false,
        child: SelectionContainer.disabled(child: content),
      );
    }
    // A list of its own has a container of its own, which keeps its blocks from what is around it.
    return PartText(child: SelectedLines(child: content));
  }
}

/// [MarkdownView] as a sliver, inside an app's `CustomScrollView`: only the blocks in view are built.
///
/// Its text is selected by an area above the scroll view: a caney page has one, and elsewhere it is a
/// `SelectableTextArea`.
class SliverMarkdown extends _Reader {
  const SliverMarkdown(
    super.text, {
    super.key,
    super.onLink,
    super.followsAlso,
    super.onFile,
    super.onNetworkFile,
    super.opensLinks,
    super.picture,
    super.code,
    super.words,
    super.lineBreaks,
    super.showHidden,
    super.copyCode,
    super.selectableText,
    super.style,
    this.copiedAt,
  });

  /// The message of the `CopiedList` around it that this text is, or a part of.
  final int? copiedAt;

  @override
  Widget _setOut(List<_Entry> blocks, double gap) => SliverList.builder(
    itemCount: blocks.length,
    itemBuilder: (_, i) {
      final Widget block = Padding(
        key: blocks[i].block.key,
        padding: EdgeInsets.only(top: i == 0 ? 0 : blocks[i].space(gap)),
        child: blocks[i].block,
      );
      if (!selectableText) {
        return SelectionContainer.disabled(key: block.key, child: block);
      }
      final at = copiedAt;
      return at == null
          ? block
          : CopiedBlock.at(at, key: block.key, child: block);
    },
  );
}

/// A block as a viewer of caney's is given it: what was read, and the widget that draws it with the room above it.
typedef ReadBlock = ({md.Node node, Widget block});

/// [MarkdownView]'s blocks for a viewer of caney's that sets them out itself. Not part of `markdown.dart`.
class MarkdownBlocks extends _Reader {
  const MarkdownBlocks(
    super.text, {
    super.key,
    required this.setOut,
    super.onLink,
    super.followsAlso,
    super.code,
  });

  final Widget Function(List<ReadBlock> blocks) setOut;

  @override
  Widget _setOut(List<_Entry> blocks, double gap) => PartText(
    child: SelectedLines(
      child: setOut([
        for (final (i, entry) in blocks.indexed)
          (
            node: entry.slice.node,
            block: Padding(
              key: entry.block.key,
              padding: EdgeInsets.only(top: i == 0 ? 0 : entry.space(gap)),
              child: entry.block,
            ),
          ),
      ]),
    ),
  );
}

/// A block of the view, or a stretch of a long one, as a widget.
class _Entry {
  _Entry(this.key, this.slice)
    : block = MarkdownBlock(slice.node, key: ValueKey(key), path: key);

  /// Where it is among all of them, the same as the text grows.
  final String key;
  final Slice slice;
  final MarkdownBlock block;

  double space(double gap) => slice.above.space(gap);
}

/// The text read, and its blocks as widgets, the same ones while what they draw is the same.
class _Reading {
  _Reading(VoidCallback onRead) : _paced = PacedDocument(onRead);

  final PacedDocument _paced;
  var _built = Expando<List<_Entry>>();

  /// The entries last made for the part that starts at each place, and those of the footnotes.
  final _last = <int, List<_Entry>>{};
  md.Element? _notes;
  List<_Entry> _footnotes = const [];

  /// What the entries were made with.
  List<MarkdownWords> _words = const [];
  bool _lineBreaks = false;

  void read(String text) => _paced.update(text);

  void dispose() => _paced.dispose();

  List<_Entry> entries(List<MarkdownWords> words, bool lineBreaks) {
    _paced.drawing();
    if (lineBreaks != _lineBreaks || !listEquals(words, _words)) {
      _words = [...words];
      _lineBreaks = lineBreaks;
      _built = Expando();
      _last.clear();
      _notes = null;
      _footnotes = const [];
    }
    final document = _paced.document;
    final notes = document.footnotes;
    if (!identical(notes, _notes)) {
      _notes = notes;
      _footnotes = notes == null
          ? const []
          : _make('notes', [notes], _footnotes);
    }
    return [
      for (final part in document.parts)
        ..._built[part] ??= _last[part.start] = _make(
          '${part.start}',
          part.blocks,
          _last[part.start] ?? const [],
        ),
      ..._footnotes,
    ];
  }

  /// The entries of [nodes]; one of [before] stays where it draws the same.
  List<_Entry> _make(String place, List<md.Node> nodes, List<_Entry> before) {
    final kept = {for (final entry in before) entry.key: entry};
    _Entry entry(String key, Slice slice) {
      final last = kept[key];
      return last != null &&
              last.slice.above == slice.above &&
              sameNode(last.slice.node, slice.node)
          ? last
          : _Entry(key, slice);
    }

    return [
      for (final (i, node) in nodes.indexed)
        if (node is md.Element || node.textContent.trim().isNotEmpty)
          for (final (k, slice) in prepare(
            node,
            words: _words,
            lineBreaks: _lineBreaks,
          ).indexed)
            entry(k == 0 ? '$place.$i' : '$place.$i~$k', slice),
    ];
  }
}
