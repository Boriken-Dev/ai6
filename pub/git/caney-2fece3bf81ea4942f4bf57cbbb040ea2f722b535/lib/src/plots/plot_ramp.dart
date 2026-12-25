import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' show Color, ColorSpace;

import 'package:flutter/foundation.dart';

import '../../look.dart';

/// The colours a grid's values go through, from the least to the greatest.
///
/// Colours are mixed in OKLab, where equal steps look about equal. [PlotRamp.sequential] and [PlotRamp.diverging] make one
/// from the theme.
@immutable
class PlotRamp {
  /// Two or more colours, evenly apart.
  const PlotRamp(this.stops);

  /// From the ground to the accent, by lightness first. The least is a step off the ground, so that it is seen beside a cell that
  /// is missing.
  factory PlotRamp.sequential(LookTokens look) {
    final ground = Lab.of(look.surface);
    final end = _away(Lab.of(look.accent), ground, _reach);
    return PlotRamp([ground.mix(end, _off).color, end.color]);
  }

  /// From a second hue through a neutral by the ground to the accent.
  ///
  /// The second hue is orange beside a cold accent and blue beside a warm one, which red-green colour blindness keeps apart, and its
  /// end is nearer the ground in lightness than the accent, so that the two ends differ in grey too.
  factory PlotRamp.diverging(LookTokens look) {
    final ground = Lab.of(look.surface);
    final high = _away(Lab.of(look.accent), ground, _reach);
    final angle = (high.b >= 0 ? 255 : 60) * math.pi / 180;
    final low = Lab(
      ground.l + (high.l - ground.l) * 0.75,
      math.cos(angle) * _chroma,
      math.sin(angle) * _chroma,
    ).fitted;
    final centre = ground.mix(Lab(high.l, 0, 0), _off);
    return PlotRamp([low.color, centre.color, high.color]);
  }

  /// How far from the ground a ramp begins, of its whole way, and the least lightness it covers.
  static const double _off = 0.1, _reach = 0.4;
  static const double _chroma = 0.15;

  /// [end], or where it is too near [ground] in lightness to tell steps apart, the same hue further off.
  static Lab _away(Lab end, Lab ground, double reach) {
    if ((end.l - ground.l).abs() >= reach) return end;
    final way = ground.l > 0.5 ? -reach : reach;
    return Lab(ground.l + way, end.a, end.b).fitted;
  }

  final List<Color> stops;

  /// The colour at [t], from 0 to 1.
  Color at(double t) {
    assert(stops.length > 1, 'a ramp has two colours or more');
    final place = (t.isNaN ? 0.0 : t.clamp(0.0, 1.0)) * (stops.length - 1);
    final index = math.min(place.floor(), stops.length - 2);
    final part = place - index;
    if (part == 0) return stops[index];
    if (part == 1) return stops[index + 1];
    return Lab.of(stops[index]).mix(Lab.of(stops[index + 1]), part).color;
  }

  /// The ramp in [count] steps as pixels, red first, multiplied by their alpha.
  Uint32List pixels(int count) {
    final bytes = Uint8List(count * 4);
    for (var i = 0; i < count; i++) {
      final color = at(i / (count - 1));
      int byte(double part) => (part * color.a * 255).round().clamp(0, 255);
      bytes[i * 4] = byte(color.r);
      bytes[i * 4 + 1] = byte(color.g);
      bytes[i * 4 + 2] = byte(color.b);
      bytes[i * 4 + 3] = byte(1);
    }
    return bytes.buffer.asUint32List();
  }

  @override
  bool operator ==(Object other) =>
      other is PlotRamp && listEquals(other.stops, stops);

  @override
  int get hashCode => Object.hashAll(stops);
}

/// A colour in OKLab: lightness from 0 to 1, green to red, blue to yellow.
@immutable
class Lab {
  const Lab(this.l, this.a, this.b, [this.alpha = 1]);

  factory Lab.of(Color color) {
    final srgb = color.withValues(colorSpace: ColorSpace.sRGB);
    final r = _linear(srgb.r), g = _linear(srgb.g), b = _linear(srgb.b);
    final l = _root(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
    final m = _root(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
    final s = _root(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
    return Lab(
      0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
      1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
      0.0259040371 * l + 0.7827717662 * m - 0.8057757660 * s,
      srgb.a,
    );
  }

  final double l, a, b, alpha;

  static double _linear(double c) =>
      c <= 0.04045 ? c / 12.92 : math.pow((c + 0.055) / 1.055, 2.4).toDouble();
  static double _coded(double c) => c <= 0.0031308
      ? c * 12.92
      : 1.055 * math.pow(c, 1 / 2.4).toDouble() - 0.055;
  static double _root(double c) => math.pow(math.max(0, c), 1 / 3).toDouble();

  List<double> get _rgb {
    final l_ = l + 0.3963377774 * a + 0.2158037573 * b;
    final m_ = l - 0.1055613458 * a - 0.0638541728 * b;
    final s_ = l - 0.0894841775 * a - 1.2914855480 * b;
    final x = l_ * l_ * l_, y = m_ * m_ * m_, z = s_ * s_ * s_;
    return [
      4.0767416621 * x - 3.3077115913 * y + 0.2309699292 * z,
      -1.2684380046 * x + 2.6097574011 * y - 0.3413193965 * z,
      -0.0041960863 * x - 0.7034186147 * y + 1.7076147010 * z,
    ];
  }

  /// The same lightness and hue with as much colour as a screen has.
  Lab get fitted {
    var part = 1.0;
    while (part > 0) {
      final next = Lab(l, a * part, b * part, alpha);
      if (next._rgb.every((c) => c > -1e-4 && c < 1 + 1e-4)) return next;
      part -= 0.05;
    }
    return Lab(l, 0, 0, alpha);
  }

  Color get color {
    final [r, g, b] = _rgb;
    double part(double c) => _coded(c.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    return Color.from(
      alpha: alpha,
      red: part(r),
      green: part(g),
      blue: part(b),
    );
  }

  Lab mix(Lab other, double t) {
    double between(double from, double to) => from + (to - from) * t;
    return Lab(
      between(l, other.l),
      between(a, other.a),
      between(b, other.b),
      between(alpha, other.alpha),
    );
  }
}
