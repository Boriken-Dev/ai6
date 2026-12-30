// Where a BarPlot's bars stand, which of its labels fit, and what its one sentence is made of. Nothing here draws.
import 'dart:math' as math;
import 'dart:ui';

import 'package:caney_core/text.dart';

import 'plot_axis.dart';
import 'plot_layout.dart' show PlotMark;

/// One bar, or part of a stack, of the series [series].
typedef Bar = ({Rect rect, int series});

/// A value and where it stands: its label and, where series are not stacked, its series.
typedef BarValue = ({double value, int label, int? series});

/// The values of a BarPlot, read once from its lists.
final class BarData {
  BarData(this.count, this.series, {required this.stacked}) {
    var low = 0.0, high = 0.0, values = 0, missing = 0;
    BarValue? least, greatest;
    void found(double value, int label, int? series) {
      values++;
      if (least == null || value < least!.value) {
        least = (value: value, label: label, series: series);
      }
      if (greatest == null || value > greatest!.value) {
        greatest = (value: value, label: label, series: series);
      }
    }

    for (var i = 0; i < count; i++) {
      var up = 0.0, down = 0.0, any = false;
      for (var s = 0; s < series.length; s++) {
        final value = at(s, i);
        if (value.isNaN) {
          if (!stacked) missing++;
          continue;
        }
        any = true;
        if (stacked) {
          value < 0 ? down += value : up += value;
        } else {
          found(value, i, s);
          low = math.min(low, value);
          high = math.max(high, value);
        }
      }
      if (stacked && any) {
        found(up + down, i, null);
        if (up.isFinite) high = math.max(high, up);
        if (down.isFinite) low = math.min(low, down);
      } else if (stacked && series.isNotEmpty) {
        missing++;
      }
    }
    this.low = low;
    this.high = high;
    this.values = values;
    this.missing = missing;
    this.least = least;
    this.greatest = greatest;
  }

  /// How many labels there are.
  final int count;
  final List<List<double>> series;
  final bool stacked;

  /// The least and the greatest that a bar or a stack reaches, 0 among them.
  late final double low, high;

  /// How many values there are and how many are missing; where stacked both count stacks.
  late final int values, missing;
  late final BarValue? least, greatest;

  /// NaN where the value is missing, as one that is not finite is.
  double at(int series, int label) {
    final list = this.series[series];
    final value = label < list.length ? list[label] : double.nan;
    return value.isFinite ? value : double.nan;
  }
}

/// From 0, or below it, to the values: [axis]'s own ends where it has them, never past 0, else round ones.
PlotScale barScale(PlotAxis axis, BarData data) {
  double? given(double? end) => end != null && end.isFinite ? end : null;
  final (first, last) = (given(axis.first), given(axis.last));
  var low = math.min(0.0, first ?? data.low);
  var high = math.max(0.0, last ?? data.high);
  if (low == high) high = low + 1;
  final step = niceStep(high / 5 - low / 5);
  if (step > 0) {
    final under = (low / step + 1e-9).floorToDouble() * step;
    final over = (high / step - 1e-9).ceilToDouble() * step;
    if (first == null && under.isFinite) low = under;
    if (last == null && over.isFinite) high = over;
  }
  return PlotScale(axis, low, high);
}

/// The narrowest a bar is drawn by itself, and the widest.
const _narrowest = 1.5, _widest = 64.0;

/// The bars in [size], by label and then by series. Where they are narrower than pixels, each pixel has the longest of its own.
List<Bar> barsOf(
  BarData data,
  PlotScale scale,
  Size size, {
  required bool mirrored,
}) {
  final series = data.series.length;
  if (data.count == 0 || series == 0 || size.isEmpty) return const [];
  final slot = size.width / data.count;
  final beside = data.stacked ? 1 : series;
  final group = math.min(slot >= 6 ? slot * .8 : slot, _widest * beside);
  final dense = group / beside < _narrowest;

  double y(double value) =>
      (1 - scale.fraction(scale.clamp(value))) * size.height;
  Rect bar(double x, double width, double from, double to, bool below) {
    var top = math.min(y(from), y(to)), bottom = math.max(y(from), y(to));
    // A value too small to see, and a zero, are a line.
    if (bottom - top < 1) {
      below
          ? bottom = math.min(size.height, (top = y(from)) + 1)
          : top = math.max(0, (bottom = y(from)) - 1);
    }
    return Rect.fromLTRB(x, top, x + width, bottom);
  }

  final found = <Bar>[];
  void stack(double x, double width, int up, int down) {
    var over = 0.0, under = 0.0;
    for (var s = 0; s < series; s++) {
      for (final (label, below) in [(up, false), (down, true)]) {
        final value = data.at(s, label);
        if (value.isNaN || (value < 0) != below) continue;
        final from = below ? under : over;
        var rect = bar(x, width, from, from + value, below);
        // A line of the ground between two parts, where there is room for one.
        if (from != 0 && rect.height > 2) {
          rect = below
              ? Rect.fromLTRB(rect.left, rect.top + 1, rect.right, rect.bottom)
              : Rect.fromLTRB(rect.left, rect.top, rect.right, rect.bottom - 1);
        }
        found.add((rect: rect, series: s));
        below ? under += value : over += value;
      }
    }
  }

  if (!dense) {
    var width = group / beside;
    if (width > 4 && beside > 1) width -= 1;
    for (var i = 0; i < data.count; i++) {
      final left = mirrored ? size.width - (i + 1) * slot : i * slot;
      final start = left + (slot - group) / 2;
      if (data.stacked) {
        stack(start, width, i, i);
        continue;
      }
      for (var s = 0; s < series; s++) {
        final value = data.at(s, i);
        if (value.isNaN) continue;
        final at = start + (mirrored ? beside - 1 - s : s) * group / beside;
        found.add((rect: bar(at, width, 0, value, value < 0), series: s));
      }
    }
    return found;
  }

  final columns = math.max(1, size.width.floor());
  final wide = size.width / columns;
  for (var column = 0; column < columns; column++) {
    final from = (column * data.count / columns).floor();
    final to = math.max(
      from + 1,
      ((column + 1) * data.count / columns).floor(),
    );
    final x = mirrored ? size.width - (column + 1) * wide : column * wide;
    if (data.stacked) {
      var up = from, down = from, most = 0.0, least = 0.0;
      for (var i = from; i < to; i++) {
        var over = 0.0, under = 0.0;
        for (var s = 0; s < series; s++) {
          final value = data.at(s, i);
          if (value.isNaN) continue;
          value < 0 ? under += value : over += value;
        }
        if (over > most) (up, most) = (i, over);
        if (under < least) (down, least) = (i, under);
      }
      stack(x, wide, up, down);
      continue;
    }
    final ends = <Bar>[];
    for (var s = 0; s < series; s++) {
      double? high, low;
      for (var i = from; i < to; i++) {
        final value = data.at(s, i);
        if (value.isNaN) continue;
        if (value >= 0) {
          high = high == null ? value : math.max(high, value);
        } else {
          low = low == null ? value : math.min(low, value);
        }
      }
      if (high != null) {
        ends.add((rect: bar(x, wide, 0, high, false), series: s));
      }
      if (low != null) ends.add((rect: bar(x, wide, 0, low, true), series: s));
    }
    // The longer first, so that a shorter one is drawn over it and seen.
    ends.sort((a, b) => b.rect.height.compareTo(a.rect.height));
    found.addAll(ends);
  }
  return found;
}

/// The labels under the bars that have room, evenly picked, and cut where one is longer than its room.
List<PlotMark> barLabels(
  List<String> labels,
  double width,
  double Function(String text) measure, {
  required bool mirrored,
}) {
  final count = labels.length;
  if (count == 0 || width <= 0) return const [];
  final slot = width / count;
  final most = math.min(width, math.max(64.0, width / 4));
  String said(int i) => oneLine(labels[i]);
  String fit(String label) {
    if (measure(label) <= most) return label;
    final runes = label.runes.toList();
    var low = 0, high = runes.length;
    while (low < high) {
      final half = (low + high + 1) ~/ 2;
      final cut = '${String.fromCharCodes(runes.take(half))}…';
      measure(cut) <= most ? low = half : high = half - 1;
    }
    return '${String.fromCharCodes(runes.take(low))}…';
  }

  // Some of them say how wide they are: measuring thousands would take a frame's time.
  var widest = 0.0;
  final some = math.max(1, count ~/ 200);
  for (var i = 0; i < count; i += some) {
    widest = math.max(widest, measure(said(i)));
  }
  var every = math.max(1, ((math.min(widest, most) + 12) / slot).ceil());
  while (true) {
    final marks = <PlotMark>[
      for (var i = 0; i < count; i += every)
        (
          at: mirrored ? width - (i + .5) * slot : (i + .5) * slot,
          label: fit(said(i)),
        ),
    ];
    // One that was not among the measured may be wider still.
    var touch = false;
    for (var i = 1; i < marks.length && !touch; i++) {
      touch =
          (marks[i].at - marks[i - 1].at).abs() <
          (measure(marks[i].label) + measure(marks[i - 1].label)) / 2 + 4;
    }
    if (!touch) return marks;
    every++;
  }
}
