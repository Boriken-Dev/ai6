import 'dart:collection';
import 'dart:math' as math;
import 'dart:ui';

import 'package:flutter/foundation.dart';

import 'plot_window.dart';

/// The two edges of a band as one series, so a [SeriesSummary] can find the least and the greatest of a run.
///
/// Each point is its lesser value and then its greater. A point with a NaN in either edge is two missing values, so the
/// other edge is not a number there. [span] is that point range in these samples.
class BandSamples extends ListBase<double> {
  BandSamples(this.low, this.high);

  final List<double> low, high;

  /// The samples of points [from] to [to], for [SeriesSummary.between].
  static (int, int) span(int from, int to) => (from * 2, to * 2);

  @override
  int get length => low.length * 2;

  @override
  set length(int _) => throw UnsupportedError('fixed');

  @override
  double operator [](int index) {
    final a = low[index ~/ 2], b = high[index ~/ 2];
    if (a.isNaN || b.isNaN) return double.nan;
    return index.isEven ? math.min(a, b) : math.max(a, b);
  }

  @override
  void operator []=(int index, double value) => throw UnsupportedError('fixed');
}

/// The least and the greatest of any run of a series, found without walking the run.
///
/// The points are walked once, into blocks of [_block], and those into blocks of [_step] of theirs, and so on.
class SeriesSummary {
  SeriesSummary(this.values) {
    var least = double.infinity, greatest = double.negativeInfinity;
    final count = (values.length + _block - 1) ~/ _block;
    var lows = Float64List(count), highs = Float64List(count);
    for (var block = 0; block < count; block++) {
      final end = math.min((block + 1) * _block, values.length);
      var low = double.infinity, high = double.negativeInfinity;
      for (var i = block * _block; i < end; i++) {
        final value = values[i];
        if (value < low) low = value;
        if (value > high) high = value;
        if (!value.isFinite) continue;
        if (value < least) least = value;
        if (value > greatest) greatest = value;
      }
      lows[block] = low;
      highs[block] = high;
    }
    _levels.add((lows: lows, highs: highs));
    while (lows.length > _step) {
      final below = _levels.last;
      final size = (lows.length + _step - 1) ~/ _step;
      lows = Float64List(size)..fillRange(0, size, double.infinity);
      highs = Float64List(size)..fillRange(0, size, double.negativeInfinity);
      for (var i = 0; i < below.lows.length; i++) {
        final to = i ~/ _step;
        lows[to] = math.min(lows[to], below.lows[i]);
        highs[to] = math.max(highs[to], below.highs[i]);
      }
      _levels.add((lows: lows, highs: highs));
    }
    finite = least > greatest ? null : (least: least, greatest: greatest);
  }

  static const int _block = 16, _step = 4;

  final List<double> values;

  /// A block with no numbers has a least above its greatest.
  final _levels = <({Float64List lows, Float64List highs})>[];

  /// The least and the greatest that are not infinite; null with none.
  late final ({double least, double greatest})? finite;

  /// The least and the greatest of the points [from] to [to], [to] not among them; null where all are missing.
  ({double low, double high})? between(int from, int to) {
    from = math.max(0, from);
    to = math.min(values.length, to);
    var low = double.infinity, high = double.negativeInfinity;
    void take(double a, double b) {
      if (a < low) low = a;
      if (b > high) high = b;
    }

    while (from < to && from % _block != 0) {
      take(values[from], values[from]);
      from++;
    }
    while (from < to && to % _block != 0) {
      to--;
      take(values[to], values[to]);
    }
    from ~/= _block;
    to ~/= _block;
    for (final (level, (:lows, :highs)) in _levels.indexed) {
      final top = level == _levels.length - 1;
      while (from < to && (top || from % _step != 0)) {
        take(lows[from], highs[from]);
        from++;
      }
      while (from < to && to % _step != 0) {
        to--;
        take(lows[to], highs[to]);
      }
      if (from >= to) break;
      from ~/= _step;
      to ~/= _step;
    }
    return low > high ? null : (low: low, high: high);
  }
}

/// How the points of a series lie on a width: each by itself, or where there are more than two a pixel, in bins a pixel wide.
///
/// Bins are counted from the first point and not from the edge of the view, so a pan moves them and changes none.
@immutable
class SeriesBins {
  const SeriesBins(this.count, this.window, this.width);

  final int count;
  final PlotWindow window;
  final double width;

  /// The points a pixel.
  double get _each => window.span * (count - 1) / width;
  bool get binned => _each > 2;

  /// Where point [index], or a place between two, is, from the left of a plot that is not mirrored.
  double x(double index) =>
      count < 2 ? width / 2 : window.toView(index / (count - 1)) * width;

  /// The points of the bin at [fraction] of the axis: one where they are drawn by themselves.
  (int, int) at(double fraction) {
    final index = fraction * (count - 1);
    if (!binned) {
      final near = index.round().clamp(0, count - 1);
      return (near, near + 1);
    }
    return _bin((index / _each).floor());
  }

  (int, int) _bin(int bin) =>
      ((bin * _each).ceil(), ((bin + 1) * _each).ceil());

  /// The first and the last bin in view.
  int get _firstBin => (window.from * (count - 1) / _each).floor();
  int get _lastBin =>
      ((window.from + window.span) * (count - 1) / _each).ceil();

  @override
  bool operator ==(Object other) =>
      other is SeriesBins &&
      other.count == count &&
      other.window == window &&
      other.width == width;

  @override
  int get hashCode => Object.hash(count, window, width);
}

/// The line and the area of the part of a series that is in view.
///
/// A summary of [BandSamples] is a band: the area is the room between the edges, and each edge is a line. A series fills
/// down to [base] when it has one.
class SeriesShape {
  /// [y] is where a value lies; the area is between the line and [base].
  SeriesShape(
    SeriesSummary summary,
    SeriesBins bins, {
    required bool mirrored,
    required double Function(double value) y,
    required double? base,
  }) {
    double flip(double x) => mirrored ? bins.width - x : x;
    if (bins.count < 1 || bins.width <= 0) return;
    final band = summary.values is BandSamples;
    if (bins.binned) {
      _bins(summary, bins, flip, y, base, band);
    } else if (band) {
      _edges(summary.values as BandSamples, bins, flip, y);
    } else {
      _points(summary.values, bins, flip, y, base);
    }
  }

  final line = Path();
  final area = Path();

  /// Points with none beside them, which make no line.
  final alone = <Offset>[];

  void _points(
    List<double> values,
    SeriesBins bins,
    double Function(double) flip,
    double Function(double) y,
    double? base,
  ) {
    final last = bins.count - 1;
    // One more on each side, for the line that leaves the view.
    final from = (bins.window.from * last).floor().clamp(0, last);
    final to = ((bins.window.from + bins.window.span) * last).ceil().clamp(
      0,
      last,
    );
    var run = <Offset>[];
    void end() {
      if (run.length == 1) alone.add(run.single);
      if (run.length > 1) {
        line.addPolygon(run, false);
        if (base != null) {
          area.addPolygon([
            Offset(run.first.dx, base),
            ...run,
            Offset(run.last.dx, base),
          ], true);
        }
      }
      run = [];
    }

    for (var i = from; i <= to; i++) {
      final value = values[i];
      if (value.isNaN) {
        end();
      } else {
        run.add(Offset(flip(bins.x(i.toDouble())), y(value)));
      }
    }
    end();
  }

  /// The two edges of a band, and the room between them. A point with none beside it is still drawn.
  void _edges(
    BandSamples samples,
    SeriesBins bins,
    double Function(double) flip,
    double Function(double) y,
  ) {
    final last = bins.count - 1;
    final from = (bins.window.from * last).floor().clamp(0, last);
    final to = ((bins.window.from + bins.window.span) * last).ceil().clamp(
      0,
      last,
    );
    var top = <Offset>[], bottom = <Offset>[];
    void end() {
      if (top.length == 1) {
        final upper = top.single, lower = bottom.single;
        if ((upper.dy - lower.dy).abs() >= 1) {
          line.addPolygon([upper, lower], false);
        } else {
          alone.add(upper);
        }
      } else if (top.length > 1) {
        line.addPolygon(top, false);
        line.addPolygon(bottom, false);
        area.addPolygon([...top, ...bottom.reversed], true);
      }
      top = [];
      bottom = [];
    }

    final low = samples.low, high = samples.high;
    for (var i = from; i <= to; i++) {
      final a = low[i], b = high[i];
      if (a.isNaN || b.isNaN) {
        end();
      } else {
        final x = flip(bins.x(i.toDouble()));
        top.add(Offset(x, y(math.max(a, b))));
        bottom.add(Offset(x, y(math.min(a, b))));
      }
    }
    end();
  }

  void _bins(
    SeriesSummary summary,
    SeriesBins bins,
    double Function(double) flip,
    double Function(double) y,
    double? base,
    bool band,
  ) {
    var run = <Offset>[];
    var over = <Offset>[], under = <Offset>[];
    void end() {
      if (run.isNotEmpty) line.addPolygon(run, false);
      if (over.length > 1) area.addPolygon([...over, ...under.reversed], true);
      run = [];
      over = [];
      under = [];
    }

    for (var bin = bins._firstBin; bin <= bins._lastBin; bin++) {
      final (from, to) = bins._bin(bin);
      if (from >= bins.count) break;
      final (start, stop) = band ? BandSamples.span(from, to) : (from, to);
      final span = summary.between(start, stop);
      if (span == null) {
        end();
        continue;
      }
      final x = flip(bins.x((bin + 0.5) * bins._each));
      final high = y(span.high), low = y(span.low);
      // From the end that is nearer the last bin's, and never less than a pixel, so that a bin by itself is seen.
      final up =
          run.isEmpty || (run.last.dy - high).abs() < (run.last.dy - low).abs();
      final ends = [Offset(x, high), Offset(x, math.max(low, high + 1))];
      run.addAll(up ? ends : ends.reversed);
      if (base != null) {
        over.add(Offset(x, math.min(high, base)));
        under.add(Offset(x, math.max(low, base)));
      } else if (band) {
        over.add(Offset(x, high));
        under.add(Offset(x, math.max(low, high + 1)));
      }
    }
    end();
  }
}
