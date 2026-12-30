// The words of a block: the parser's inline nodes as pieces, each with its style and the link it is part of.
import 'package:caney_core/text.dart' as core;
import 'package:markdown/markdown.dart' as md;
import 'package:material_ui/material_ui.dart';

import 'prepare.dart' show joinedLines;
import 'scope.dart';

final _half = RegExp(r'\p{Cs}', unicode: true);

/// [text] as it is drawn: with [hidden], what is not seen is written out; else only half of a character, which nothing
/// can draw, is replaced.
String drawn(String text, {required bool hidden}) =>
    hidden ? core.showHidden(text) : text.replaceAll(_half, '\uFFFD');

/// A stretch of the words in one style, or a picture of the app's in their line.
class Piece {
  Piece(this.text, this.style, {this.spoken, this.picture});

  /// As it is shown.
  final String text;
  final TextStyle style;

  /// What a screen reader is told instead of the text.
  final String? spoken;
  final Widget? picture;
}

/// Pieces that are one link, or none.
class Run {
  Run({this.address, this.own = false});

  /// Where the link leads, null for no link.
  final String? address;

  /// Whether the address is the app's own, from its words.
  final bool own;
  final List<Piece> pieces = [];

  /// The words of the link.
  String get label => pieces
      .map((piece) => piece.picture == null ? piece.text : piece.spoken ?? '')
      .join();
}

/// Reads inline nodes into [runs].
class Inline {
  Inline({
    required this.lineBreaks,
    required this.showHidden,
    required this.inlineCode,
    required this.link,
    required this.pictureWord,
    required this.footnoteWord,
    this.picture,
  });

  /// The words as the reader of [scope] shows them.
  factory Inline.of(
    BuildContext context,
    ReaderScope scope,
    Sheet sheet, {
    required bool literal,
    required String pictureWord,
    required String Function(int number) footnoteWord,
  }) => Inline(
    lineBreaks: literal || scope.lineBreaks,
    showHidden: scope.showHidden,
    inlineCode: sheet.inlineCode,
    link: sheet.link,
    pictureWord: pictureWord,
    footnoteWord: footnoteWord,
    picture: scope.picture == null
        ? null
        : (address, alt) => scope.picture!(context, address, alt),
  );

  final bool lineBreaks, showHidden;
  final TextStyle Function(TextStyle around) inlineCode, link;
  final String pictureWord;
  final String Function(int number) footnoteWord;
  final Widget? Function(String address, String alt)? picture;

  final List<Run> runs = [];

  /// The text as it was written, which says which way it runs.
  final StringBuffer written = StringBuffer();

  Run? _link;

  String _shown(String text) => drawn(text, hidden: showHidden);

  void _add(Piece piece) {
    var run = _link;
    if (run == null) {
      if (runs.isEmpty || runs.last.address != null) runs.add(Run());
      run = runs.last;
    }
    run.pieces.add(piece);
  }

  void _write(String text, TextStyle style) {
    if (text.isEmpty) return;
    written.write(text);
    _add(Piece(_shown(text), style));
  }

  /// The words of [nodes] in [style].
  void read(List<md.Node> nodes, TextStyle style) {
    final text = StringBuffer();
    void flush({bool trim = false}) {
      if (text.isEmpty) return;
      final found = text.toString();
      text.clear();
      _text(trim ? found.trimRight() : found, style);
    }

    for (final node in nodes) {
      // The parser splits words here and there: what is looked for in them is looked for in all of them.
      if (node is! md.Element) {
        text.write(node.textContent);
        continue;
      }
      final backref = node.attributes['class'] == 'footnote-backref';
      flush(trim: backref);
      if (!backref) _element(node, style);
    }
    flush();
  }

  void _text(String text, TextStyle style) {
    if (!lineBreaks) text = joinedLines(text);
    _write(text, _link == null ? style : link(style));
  }

  void _open(Run run, void Function() read) {
    runs.add(run);
    _link = run;
    read();
    _link = null;
    // A link with no words to press shows where it leads.
    if (run.label.trim().isEmpty) {
      run.pieces.add(Piece(_shown(run.address!), link(const TextStyle())));
    }
  }

  void _element(md.Element element, TextStyle style) {
    final children = element.children ?? const <md.Node>[];
    switch (element.tag) {
      case 'em':
        read(children, style.copyWith(fontStyle: FontStyle.italic));
      case 'strong':
        read(children, style.copyWith(fontWeight: FontWeight.bold));
      case 'del':
        read(
          children,
          style.copyWith(
            decoration: TextDecoration.combine([
              TextDecoration.lineThrough,
              ?style.decoration,
            ]),
          ),
        );
      case 'code':
        _write(
          element.textContent,
          inlineCode(_link == null ? style : link(style)),
        );
      case 'a':
        final address = element.attributes['href'] ?? '';
        if (_link != null) {
          read(children, style);
        } else {
          _open(
            Run(address: address, own: element.attributes['data-own'] != null),
            () => read(children, style),
          );
        }
      case 'img':
        _image(element, style);
      case 'br':
        written.write('\n');
        _add(Piece('\n', style));
      case 'sup' when element.attributes['class'] == 'footnote-ref':
        final number = element.textContent;
        _add(
          Piece(
            number,
            style.copyWith(
              fontSize: (style.fontSize ?? 14) * .75,
              fontFeatures: const [FontFeature.superscripts()],
            ),
            spoken: footnoteWord(int.tryParse(number) ?? 0),
          ),
        );
      case 'input':
        break;
      default:
        read(children, style);
    }
  }

  void _image(md.Element element, TextStyle style) {
    final alt = element.attributes['alt'] ?? '';
    final shown = _shown(alt);
    final drawn = picture?.call(element.attributes['src'] ?? '', shown);
    final around = _link == null ? style : link(style);
    written.write(alt);
    _add(
      drawn != null
          ? Piece('\uFFFC', around, spoken: shown, picture: drawn)
          : Piece(shown.isEmpty ? pictureWord : shown, around),
    );
  }
}
