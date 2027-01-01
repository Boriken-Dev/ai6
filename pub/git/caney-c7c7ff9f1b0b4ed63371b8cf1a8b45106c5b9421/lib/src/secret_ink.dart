import 'dart:math' as math;

import 'package:flutter/rendering.dart';
import 'package:flutter/widgets.dart';

/// A secret while it is seen. What is drawn of it goes with [drop], whether or not a frame comes after.
class SecretHold extends ChangeNotifier {
  SecretHold(String secret) : _secret = secret;

  String? _secret;

  /// Null once it was dropped.
  String? get secret => _secret;

  void drop() {
    _secret = null;
    notifyListeners();
  }
}

/// How a piece of a secret is drawn.
enum SecretInk {
  letter,
  digit,
  sign,

  /// One space between two characters that are seen: its ground alone.
  space,

  /// The number of a character that is not seen.
  number,

  /// The end of a line that another follows.
  line,
}

// Controls, formats, spaces, private and lone halves; what Unicode calls ignorable, such as a filler that is a letter by its class; and
// Braille's blank.
final _unseen = RegExp(
  r'[\p{C}\p{Z}\p{Default_Ignorable_Code_Point}\u2800]',
  unicode: true,
);
final _letter = RegExp(r'^\p{L}', unicode: true);
final _digit = RegExp(r'^\p{N}', unicode: true);
final _mark = RegExp(r'^\p{M}', unicode: true);

bool _isUnseen(int rune) =>
    rune >= 0xD800 && rune <= 0xDFFF ||
    _unseen.hasMatch(String.fromCharCode(rune));

String _numberOf(int rune) =>
    'U+${rune.toRadixString(16).toUpperCase().padLeft(4, '0')}';

/// [secret] in the pieces it is drawn in.
List<(SecretInk, String)> secretPieces(String secret) {
  final pieces = <(SecretInk, String)>[];
  for (final cluster in secret.characters) {
    final runes = cluster.runes.toList();
    if (runes.any(_isUnseen)) {
      for (final rune in runes) {
        pieces.add(
          _isUnseen(rune)
              ? (SecretInk.number, _numberOf(rune))
              : (_inkOf(String.fromCharCode(rune)), String.fromCharCode(rune)),
        );
      }
    } else if (_mark.hasMatch(cluster)) {
      // A mark with nothing to stand on.
      pieces.addAll([
        for (final rune in runes) (SecretInk.number, _numberOf(rune)),
      ]);
    } else {
      pieces.add((_inkOf(cluster), cluster));
    }
  }
  bool seen(int at) =>
      at >= 0 &&
      at < pieces.length &&
      const {
        SecretInk.letter,
        SecretInk.digit,
        SecretInk.sign,
      }.contains(pieces[at].$1);
  return [
    for (final (at, piece) in pieces.indexed)
      if (piece == (SecretInk.number, 'U+0020') && seen(at - 1) && seen(at + 1))
        (SecretInk.space, ' ')
      else if (piece == (SecretInk.number, 'U+000A') && at < pieces.length - 1)
        (SecretInk.line, '\n')
      else
        piece,
  ];
}

SecretInk _inkOf(String cluster) => _letter.hasMatch(cluster)
    ? SecretInk.letter
    : _digit.hasMatch(cluster)
    ? SecretInk.digit
    : SecretInk.sign;

/// A revealed secret, whole: digits have a line under them and signs a ground behind them.
///
/// It draws the text itself: a [Text] puts its words in the descriptions of the widget and render trees, which go to the log with an error.
class SecretPicture extends LeafRenderObjectWidget {
  const SecretPicture(
    this.hold, {
    super.key,
    required this.name,
    required this.style,
    required this.line,
    required this.ground,
  });

  final SecretHold hold;

  /// What a screen reader says before it.
  final String name;

  final TextStyle style;

  /// Under the digits, and behind the signs.
  final Color line, ground;

  /// [secret] as it is drawn.
  TextSpan drawn(String secret) {
    final size = style.fontSize ?? 14;
    final behind = Paint()..color = ground;
    TextSpan piece(SecretInk ink, String text) => switch (ink) {
      SecretInk.letter => TextSpan(text: text),
      SecretInk.digit => TextSpan(
        text: text,
        style: TextStyle(
          decoration: TextDecoration.underline,
          decorationColor: line,
          decorationThickness: 2,
        ),
      ),
      SecretInk.sign => TextSpan(
        text: text,
        style: TextStyle(background: behind, fontWeight: FontWeight.w600),
      ),
      // A plain space has no width where the line breaks: here it is the place to break alone. Every font has these two, and not every one
      // the thin ones.
      SecretInk.space => TextSpan(
        children: [
          TextSpan(
            text: '\u00A0',
            style: TextStyle(background: behind),
          ),
          const TextSpan(text: ' ', style: TextStyle(fontSize: .1)),
        ],
      ),
      SecretInk.number => TextSpan(
        children: [
          TextSpan(
            text: ' ',
            style: TextStyle(fontSize: size * .3),
          ),
          TextSpan(
            text: text,
            style: TextStyle(background: behind, fontSize: size * .8),
          ),
          TextSpan(
            text: ' ',
            style: TextStyle(fontSize: size * .3),
          ),
        ],
      ),
      SecretInk.line => TextSpan(text: '$text$_leftToRight'),
    };
    return TextSpan(
      style: style,
      children: [
        const TextSpan(text: _leftToRight),
        for (final (ink, text) in secretPieces(secret)) piece(ink, text),
      ],
    );
  }

  AttributedString _said(String secret) {
    final spelled = [
      for (final (ink, text) in secretPieces(secret))
        ink == SecretInk.number ? ' $text ' : text,
    ].join();
    final said = '$name: $spelled';
    return AttributedString(
      said,
      attributes: [
        SpellOutStringAttribute(
          range: TextRange(
            start: said.length - spelled.length,
            end: said.length,
          ),
        ),
      ],
    );
  }

  @override
  RenderSecret createRenderObject(BuildContext context) =>
      _show(context, RenderSecret());

  @override
  void updateRenderObject(BuildContext context, RenderSecret renderObject) =>
      _show(context, renderObject);

  RenderSecret _show(BuildContext context, RenderSecret object) {
    final secret = hold.secret ?? '';
    return object..show(
      hold,
      drawn(secret),
      MediaQuery.textScalerOf(context),
      _said(secret),
    );
  }
}

// Every letter to the right of the one before it, as they are typed, those of a language written the other way too: until the line's end.
const _leftToRight = '\u202D';

class RenderSecret extends RenderBox with RelayoutWhenSystemFontsChangeMixin {
  // A secret reads from left to right in every language.
  final _painter = TextPainter(textDirection: TextDirection.ltr);
  AttributedString _said = AttributedString('');
  SecretHold? _hold;

  void show(
    SecretHold hold,
    TextSpan text,
    TextScaler scaler,
    AttributedString said,
  ) {
    _hold?.removeListener(_drop);
    _hold = hold..addListener(_drop);
    _painter
      ..text = text
      ..textScaler = scaler;
    _said = said;
    markNeedsLayout();
    markNeedsSemanticsUpdate();
  }

  /// What it draws, and what a screen reader hears.
  @visibleForTesting
  String get written => _painter.plainText;
  @visibleForTesting
  String get said => _said.string;

  /// The left end of the first [letter] of [written] after [from].
  @visibleForTesting
  double leftOf(String letter, int from) {
    final at = written.indexOf(letter, from);
    return (_painter..layout())
        .getBoxesForSelection(
          TextSelection(baseOffset: at, extentOffset: at + letter.length),
        )
        .first
        .left;
  }

  @override
  void systemFontsDidChange() {
    super.systemFontsDidChange();
    _painter.markNeedsLayout();
  }

  // It keeps its room until the next build.
  void _drop() {
    _painter
      ..text = const TextSpan()
      ..layout();
    _said = AttributedString('');
    markNeedsPaint();
    markNeedsSemanticsUpdate();
  }

  @override
  void dispose() {
    _hold?.removeListener(_drop);
    _painter.dispose();
    super.dispose();
  }

  Size _sizeIn(BoxConstraints constraints) {
    _painter.layout(maxWidth: constraints.maxWidth);
    return constraints.constrain(_painter.size);
  }

  @override
  double computeMinIntrinsicWidth(double height) =>
      math.min(120, computeMaxIntrinsicWidth(height));

  @override
  double computeMaxIntrinsicWidth(double height) =>
      (_painter..layout()).width.ceilToDouble();

  @override
  double computeMinIntrinsicHeight(double width) =>
      _sizeIn(BoxConstraints(maxWidth: width)).height;

  @override
  double computeMaxIntrinsicHeight(double width) =>
      computeMinIntrinsicHeight(width);

  @override
  Size computeDryLayout(BoxConstraints constraints) => _sizeIn(constraints);

  @override
  double? computeDryBaseline(
    BoxConstraints constraints,
    TextBaseline baseline,
  ) {
    _sizeIn(constraints);
    return _painter.computeDistanceToActualBaseline(baseline);
  }

  @override
  double computeDistanceToActualBaseline(TextBaseline baseline) {
    _sizeIn(constraints);
    return _painter.computeDistanceToActualBaseline(baseline);
  }

  @override
  void performLayout() => size = _sizeIn(constraints);

  @override
  bool hitTestSelf(Offset position) => false;

  @override
  void paint(PaintingContext context, Offset offset) {
    // An intrinsic size asked for since may have laid it out in another width.
    _sizeIn(constraints);
    _painter.paint(context.canvas, offset);
  }

  @override
  void describeSemanticsConfiguration(SemanticsConfiguration config) {
    super.describeSemanticsConfiguration(config);
    config
      ..isSemanticBoundary = true
      ..attributedLabel = _said
      ..textDirection = TextDirection.ltr;
  }
}
