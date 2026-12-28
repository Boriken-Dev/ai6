import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../look/look_tokens.dart';
import '../sign_in/background.dart' show contrastRatio;

export '../shell/wash.dart' show underPointer;

const _white = Color(0xFFFFFFFF), _black = Color(0xFF000000);

/// White or black, whichever reads better on [ground]: at least 4.5:1 on any.
Color readingOn(Color ground) =>
    contrastRatio(_white, ground) >= contrastRatio(_black, ground)
    ? _white
    : _black;

/// [color] moved toward black or white, its hue kept, as little as it takes to read at [minimum] on every one of
/// [grounds], which are asked for each step since a ground may be a wash of the colour itself, and to pass [also];
/// null where no such colour is.
Color? readable(
  Color color,
  List<Color> Function(Color color) grounds, {
  double minimum = 4.5,
  bool Function(Color color)? also,
}) {
  double worst(Color of, Color on) =>
      grounds(on)
          .map((g) => contrastRatio(of, g))
          .reduce((a, b) => a < b ? a : b);
  final ends = worst(_black, color) >= worst(_white, color)
      ? const [_black, _white]
      : const [_white, _black];
  for (var step = 0; step <= 100; step++) {
    for (final end in ends) {
      // To whole channel values, so that what was measured is what is drawn.
      final moved = Color(Color.lerp(color, end, step / 100)!.toARGB32());
      if (worst(moved, moved) >= minimum && (also?.call(moved) ?? true)) {
        return moved;
      }
    }
  }
  return null;
}

/// Whether [tokens] give a focus colour, and not the accent for want of one.
bool hasOwnFocus(LookTokens tokens) {
  final other = Color(tokens.accent.toARGB32() ^ 1);
  return tokens.copyWith(accent: other).focus != other;
}

/// Whether a person could take [a] for [b]: how far apart they are in lightness and hue, not in contrast.
bool lookAlike(Color a, Color b) {
  final (l1, a1, b1) = _oklab(a);
  final (l2, a2, b2) = _oklab(b);
  final dl = l1 - l2, da = a1 - a2, db = b1 - b2;
  return math.sqrt(dl * dl + da * da + db * db) < .1;
}

/// The OKLab coordinates of a colour, in which equal distances look about equal.
(double, double, double) _oklab(Color color) {
  double linear(double v) =>
      v <= .04045 ? v / 12.92 : math.pow((v + .055) / 1.055, 2.4).toDouble();
  final r = linear(color.r), g = linear(color.g), b = linear(color.b);
  double root(double v) => math.pow(v, 1 / 3).toDouble();
  final l = root(.4122214708 * r + .5363325363 * g + .0514459929 * b);
  final m = root(.2119034982 * r + .6806995451 * g + .1073969566 * b);
  final s = root(.0883024619 * r + .2817188376 * g + .6299787005 * b);
  return (
    .2104542553 * l + .793617785 * m - .0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + .4505937099 * s,
    .0259040371 * l + .7827717662 * m - .808675766 * s,
  );
}
