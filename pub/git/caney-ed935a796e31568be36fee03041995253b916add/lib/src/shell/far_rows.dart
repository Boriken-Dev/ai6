import 'dart:typed_data';

import 'package:flutter/rendering.dart';
import 'package:flutter/widgets.dart';

/// The heights of a list's rows: measured where a row was laid out, one guess for all the others.
class RowHeights {
  RowHeights(int count, this._guess)
    : _known = Float64List(count)..fillRange(0, count, double.nan),
      _total = count * _guess;

  /// Those of [count] rows in another order or number: [now] is the place now of a row that was [measured].
  factory RowHeights.moved(
    RowHeights from,
    int count,
    int? Function(int index) now,
  ) {
    final to = RowHeights(count, from._guess).._guessed = from._guessed;
    for (final was in from.measured) {
      if (now(was) case final index?) to._known[index] = from._known[was];
    }
    return to.._sum();
  }

  final Float64List _known;
  double _guess, _total;

  /// Whether the guess is from rows that were laid out.
  bool _guessed = false;

  /// The row looked at last, and where it begins. The next one is looked for from there.
  int _at = 0;
  double _top = 0;

  int get length => _known.length;

  /// The rows that were laid out.
  List<int> get measured => [
    for (var i = 0; i < length; i++)
      if (!_known[i].isNaN) i,
  ];

  double operator [](int index) => _known[index].isNaN ? _guess : _known[index];

  double topOf(int index) {
    var top = 0.0;
    for (var i = 0; i < index; i++) {
      top += this[i];
    }
    return top;
  }

  /// The row that is at [offset], the first or the last where none is.
  int rowAt(double offset) {
    while (_at > 0 && offset < _top) {
      _top -= this[--_at];
    }
    if (_at == 0) _top = 0;
    while (_at < length - 1 && offset >= _top + this[_at]) {
      _top += this[_at++];
    }
    return _at;
  }

  void _measure(int index, double height) {
    final more = height - this[index];
    _known[index] = height;
    _total += more;
    if (index < _at) _top += more;
  }

  /// Guesses again, by the rows known now.
  void _guessAgain() {
    var sum = 0.0;
    var count = 0;
    for (final height in _known) {
      if (height.isNaN) continue;
      sum += height;
      count++;
    }
    if (sum == 0) return;
    _guess = sum / count;
    _guessed = true;
    _sum();
  }

  void _forget() {
    _known.fillRange(0, length, double.nan);
    _guessed = false;
    _sum();
  }

  void _sum() {
    _top = topOf(_at);
    _total = topOf(length);
  }
}

/// A list of rows of any heights in which a jump builds the rows it lands on alone: where they are is worked out from
/// [heights]. The row at the top of the view stays where it is when a guess above it is replaced by what was measured.
class SliverFarRows extends SliverMultiBoxAdaptorWidget {
  const SliverFarRows({
    super.key,
    required super.delegate,
    required this.heights,
  });

  /// As many as there are rows; the list writes what it measures into it.
  final RowHeights heights;

  @override
  RenderSliverMultiBoxAdaptor createRenderObject(BuildContext context) =>
      _RenderFarRows(
        childManager: context as SliverMultiBoxAdaptorElement,
        heights: heights,
      );

  @override
  void updateRenderObject(
    BuildContext context,
    RenderSliverMultiBoxAdaptor renderObject,
  ) => (renderObject as _RenderFarRows).heights = heights;
}

class _RenderFarRows extends RenderSliverMultiBoxAdaptor {
  _RenderFarRows({required super.childManager, required this._heights});

  RowHeights _heights;
  set heights(RowHeights heights) {
    if (identical(_heights, heights)) return;
    _heights = heights;
    markNeedsLayout();
  }

  double? _width;

  @override
  void performLayout() {
    final constraints = this.constraints;
    final heights = _heights;
    final last = heights.length - 1;
    childManager.didStartLayout();
    childManager.setDidUnderflow(false);
    if (last < 0) {
      collectGarbage(childCount, 0);
      geometry = SliverGeometry.zero;
      childManager.didFinishLayout();
      return;
    }
    final offset = constraints.scrollOffset;
    final from = offset + constraints.cacheOrigin;
    final to = from + constraints.remainingCacheExtent;

    // One row keeps its place while the others are laid out from it: the one at the top of the view, or the last where the
    // view is at an end that was never seen.
    final atEnd =
        offset > 0 &&
        offset + constraints.viewportMainAxisExtent >= heights._total - .5 &&
        heights._known[last].isNaN;
    final fixedEnd = heights._total;
    final fixed = heights.rowAt(atEnd ? fixedEnd : offset);
    final fixedTop = heights._top;

    var low = fixed, high = fixed;
    for (var top = fixedTop; low > 0 && top > from;) {
      top -= heights[--low];
    }
    for (var end = fixedTop + heights[high]; high < last && end < to;) {
      end += heights[++high];
    }
    collectGarbage(
      calculateLeadingGarbage(firstIndex: low),
      calculateTrailingGarbage(lastIndex: high),
    );

    // The rows are as wide as the list, so at another width no height is known.
    if (_width != null && _width != constraints.crossAxisExtent) {
      heights._forget();
    }
    _width = constraints.crossAxisExtent;

    final box = constraints.asBoxConstraints();
    double laidOut(RenderBox child) {
      child.layout(box, parentUsesSize: true);
      final height = paintExtentOf(child);
      heights._measure(indexOf(child), height);
      return height;
    }

    if (firstChild == null && !addInitialChild(index: fixed)) {
      geometry = SliverGeometry.zero;
      childManager.didFinishLayout();
      return;
    }
    while (indexOf(firstChild!) > fixed) {
      if (insertAndLayoutLeadingChild(box, parentUsesSize: true) == null) break;
    }
    var child = firstChild!;
    var above = 0.0;
    var height = laidOut(child);
    RenderBox next() {
      final after = childAfter(child);
      return after != null && indexOf(after) == indexOf(child) + 1
          ? after
          : insertAndLayoutChild(box, after: child, parentUsesSize: true)!;
    }

    while (indexOf(child) < fixed) {
      above += height;
      height = laidOut(child = next());
    }
    final top = atEnd ? fixedEnd - height : fixedTop;
    var end = top + height;
    while (end < to && indexOf(child) < last) {
      end += laidOut(child = next());
    }
    var start = top - above;
    while (start > from && indexOf(firstChild!) > 0) {
      final before = insertAndLayoutLeadingChild(box, parentUsesSize: true);
      if (before == null) break;
      start -= laidOut(before);
    }
    collectGarbage(0, calculateTrailingGarbage(lastIndex: indexOf(child)));

    if (!heights._guessed) heights._guessAgain();
    final moved = heights._top - top;
    if (moved.abs() > .01) {
      geometry = SliverGeometry(scrollOffsetCorrection: moved);
      return;
    }

    var at = start;
    for (RenderBox? each = firstChild; each != null; each = childAfter(each)) {
      (each.parentData! as SliverMultiBoxAdaptorParentData).layoutOffset = at;
      at += paintExtentOf(each);
    }
    geometry = SliverGeometry(
      scrollExtent: heights._total,
      maxPaintExtent: heights._total,
      paintExtent: calculatePaintOffset(constraints, from: start, to: end),
      cacheExtent: calculateCacheOffset(constraints, from: start, to: end),
      hasVisualOverflow:
          offset > 0 || end > offset + constraints.remainingPaintExtent,
    );
    if (indexOf(child) == last) childManager.setDidUnderflow(true);
    childManager.didFinishLayout();
  }
}
