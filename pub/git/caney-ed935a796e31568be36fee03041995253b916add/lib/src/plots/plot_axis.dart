import 'dart:math' as math;

import 'package:flutter/foundation.dart';

/// A place on an axis that has a label.
@immutable
class PlotTick {
  const PlotTick(this.at, this.label);

  /// The axis' value there.
  final double at;
  final String label;
}

/// What the places, or the values, of a plot stand for, and how they are said.
@immutable
class PlotAxis {
  const PlotAxis({this.first, this.last, required this.format, this.ticks});

  /// What the first and the last point, column or row stand for; between them it goes evenly, and [last] may be the lesser.
  ///
  /// When null they are counted from 0: 0, 1, 2. For an axis of values these are the ends of its scale, the least and the
  /// greatest of the data when null.
  final double? first, last;

  /// A value of this axis in words, for its labels, the readout and a screen reader.
  final String Function(double value) format;

  /// The places to label between two values, about [most] at the most; labels that would touch are left out. When null they are at
  /// multiples of 1, 2 or 5 times a power of ten.
  final List<PlotTick> Function(double from, double to, int most)? ticks;
}

/// An axis with its ends known: a place on it is a fraction from 0, its first end, to 1.
class PlotScale {
  PlotScale(this.axis, this.first, this.last, {this.whole = false});

  /// The scale of [count] points, columns or rows.
  factory PlotScale.of(PlotAxis axis, int count) {
    final first = _finite(axis.first) ?? 0;
    final last = _finite(axis.last);
    return PlotScale(
      axis,
      first,
      last ?? first + math.max(0, count - 1),
      whole: last == null,
    );
  }

  /// The scale of values, [least] and [greatest] being the finite ones of the data, null where it has none.
  factory PlotScale.values(
    PlotAxis axis,
    ({double least, double greatest})? data,
  ) => PlotScale(
    axis,
    _finite(axis.first) ?? data?.least ?? 0,
    _finite(axis.last) ?? data?.greatest ?? _finite(axis.first) ?? 0,
  );

  static double? _finite(double? value) =>
      value != null && value.isFinite ? value : null;

  final PlotAxis axis;
  final double first, last;

  /// Whether it counts things, which have no labels between them.
  final bool whole;

  /// Where [value] is, below 0 and above 1 past the ends; the middle of a scale with no width.
  double fraction(double value) => first == last
      ? 0.5
      // By halves: the distance between two ends may be more than a double holds.
      : (value / 2 - first / 2) / (last / 2 - first / 2);

  double at(double fraction) => first * (1 - fraction) + last * fraction;

  double clamp(double value) =>
      first <= last ? value.clamp(first, last) : value.clamp(last, first);

  /// The labels between two fractions, about [most] of them.
  List<PlotTick> ticks(double from, double to, int most) {
    if (most < 1) return const [];
    final a = at(from), b = at(to);
    final given = axis.ticks?.call(a, b, most);
    if (given != null) {
      return [
        for (final tick in given)
          if (tick.at.isFinite) tick,
      ];
    }
    return [
      for (final value in niceValues(a, b, most, least: whole ? 1 : 0))
        PlotTick(value, axis.format(value)),
    ];
  }
}

/// The least of 1, 2 and 5 times a power of ten that is not less than [value], as a whole number and a power of ten.
({int times, int power}) _nice(double value) {
  var power = (math.log(value) / math.ln10).floor();
  final part = value / math.pow(10.0, power);
  for (final times in const [1, 2, 5]) {
    if (part <= times * (1 + 1e-9)) return (times: times, power: power);
  }
  power++;
  return (times: 1, power: power);
}

/// [count] steps of [step]; dividing by a whole number keeps 3 tenths 0.3.
double _multiple(double count, ({int times, int power}) step) => step.power < 0
    ? count * step.times / math.pow(10.0, -step.power)
    : count * step.times * math.pow(10.0, step.power);

/// A step of 1, 2 or 5 times a power of ten, [value] or a little more; 0 for a [value] that is not above 0.
double niceStep(double value) =>
    value.isFinite && value > 1e-300 ? _multiple(1, _nice(value)) : 0;

/// At most [most] and one round values between [a] and [b], in order, their step not below [least].
List<double> niceValues(double a, double b, int most, {double least = 0}) {
  if (!a.isFinite || !b.isFinite || most < 1) return const [];
  final low = math.min(a, b), high = math.max(a, b);
  final raw = math.max(high / most - low / most, least);
  if (low == high || raw < 1e-300) return [low];
  final step = _nice(raw);
  final size = _multiple(1, step);
  if (!size.isFinite) return const [];
  // Ends that are a multiple but for the last digit count as one.
  final from = (low / size - 1e-9).ceilToDouble();
  final to = (high / size + 1e-9).floorToDouble();
  return [
    for (var i = 0; i <= most && from + i <= to; i++) _multiple(from + i, step),
  ];
}

/// The finite least and greatest of [values]; null with none.
({double least, double greatest})? extentOf(List<double> values) {
  var least = double.infinity, greatest = double.negativeInfinity;
  for (var i = 0; i < values.length; i++) {
    final value = values[i];
    if (!value.isFinite) continue;
    if (value < least) least = value;
    if (value > greatest) greatest = value;
  }
  return least > greatest ? null : (least: least, greatest: greatest);
}
