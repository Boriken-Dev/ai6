// An item's marker and a quote's bar, which give way where they would leave the words too little room: a stranger's text
// nests as it likes, with numbers as long as it likes.
import 'dart:math' as math;

import 'package:flutter/rendering.dart';
import 'package:material_ui/material_ui.dart';

/// The room words are left at least, in sizes of the letters; all there is where that is less.
const roomForWords = 8;

/// Whether [width] is room for [taken] beside words that need [least].
bool _fits(double width, double taken, double least) =>
    !width.isFinite || width - taken >= math.min(width, least);

/// [marker] beside [content], on its first line; above it where it would take more than half the room or leave less than
/// [least], or where [stacked].
class Marked extends MultiChildRenderObjectWidget {
  Marked({
    super.key,
    required Widget marker,
    required Widget content,
    required this.wide,
    required this.least,
    required this.stacked,
  }) : super(children: [marker, content]);

  /// The least width of the marker beside the content.
  final double wide;
  final double least;
  final bool stacked;

  @override
  RenderMarked createRenderObject(BuildContext context) =>
      RenderMarked(wide, least, stacked, Directionality.of(context));

  @override
  void updateRenderObject(BuildContext context, RenderMarked renderObject) {
    renderObject
      ..wide = wide
      ..least = least
      ..stacked = stacked
      ..direction = Directionality.of(context)
      ..markNeedsLayout();
  }
}

class _MarkedData extends ContainerBoxParentData<RenderBox> {}

typedef _Arranged = ({Size size, Offset marker, Offset content});

class RenderMarked extends RenderBox
    with
        ContainerRenderObjectMixin<RenderBox, _MarkedData>,
        RenderBoxContainerDefaultsMixin<RenderBox, _MarkedData> {
  RenderMarked(this.wide, this.least, this.stacked, this.direction);

  double wide, least;
  bool stacked;
  TextDirection direction;

  @override
  void setupParentData(RenderBox child) {
    if (child.parentData is! _MarkedData) child.parentData = _MarkedData();
  }

  /// Where the two go within [constraints], sized by [layout] and set on one line by [baseline].
  _Arranged _arrange(
    BoxConstraints constraints,
    ChildLayouter layout,
    double? Function(RenderBox child, BoxConstraints constraints) baseline,
  ) {
    final marker = firstChild!, content = lastChild!;
    final width = constraints.maxWidth;
    final ofMarker = BoxConstraints(
      minWidth: math.min(wide, width),
      maxWidth: width,
    );
    final m = layout(marker, ofMarker);
    final beside =
        !stacked && m.width <= width / 2 && _fits(width, m.width, least);
    final ofContent = BoxConstraints(
      maxWidth: beside ? width - m.width : width,
    );
    final c = layout(content, ofContent);
    var markerTop = 0.0, contentTop = beside ? 0.0 : m.height;
    if (beside) {
      final first = baseline(marker, ofMarker),
          second = baseline(content, ofContent);
      if (first != null && second != null) {
        final line = math.max(first, second);
        markerTop = line - first;
        contentTop = line - second;
      }
    }
    final size = constraints.constrain(
      Size(
        beside ? m.width + c.width : math.max(m.width, c.width),
        math.max(markerTop + m.height, contentTop + c.height),
      ),
    );
    final leftToRight = direction == TextDirection.ltr;
    return (
      size: size,
      marker: Offset(leftToRight ? 0 : size.width - m.width, markerTop),
      content: Offset(
        leftToRight
            ? (beside ? m.width : 0)
            : size.width - c.width - (beside ? m.width : 0),
        contentTop,
      ),
    );
  }

  @override
  void performLayout() {
    final arranged = _arrange(
      constraints,
      ChildLayoutHelper.layoutChild,
      (child, _) =>
          child.getDistanceToBaseline(TextBaseline.alphabetic, onlyReal: true),
    );
    size = arranged.size;
    (firstChild!.parentData! as _MarkedData).offset = arranged.marker;
    (lastChild!.parentData! as _MarkedData).offset = arranged.content;
  }

  _Arranged _dry(BoxConstraints constraints) => _arrange(
    constraints,
    ChildLayoutHelper.dryLayoutChild,
    (child, constraints) =>
        child.getDryBaseline(constraints, TextBaseline.alphabetic),
  );

  @override
  Size computeDryLayout(BoxConstraints constraints) => _dry(constraints).size;

  @override
  double? computeDryBaseline(
    BoxConstraints constraints,
    TextBaseline baseline,
  ) {
    final arranged = _dry(constraints);
    final width = constraints.maxWidth;
    final marker = firstChild!.getDryBaseline(
      BoxConstraints(minWidth: math.min(wide, width), maxWidth: width),
      baseline,
    );
    if (marker != null) return arranged.marker.dy + marker;
    final content = lastChild!.getDryBaseline(
      BoxConstraints(maxWidth: width),
      baseline,
    );
    return content == null ? null : arranged.content.dy + content;
  }

  @override
  double computeMinIntrinsicWidth(double height) => math.max(
    firstChild!.getMinIntrinsicWidth(height),
    lastChild!.getMinIntrinsicWidth(height),
  );
  @override
  double computeMaxIntrinsicWidth(double height) =>
      math.max(wide, firstChild!.getMaxIntrinsicWidth(height)) +
      lastChild!.getMaxIntrinsicWidth(height);
  @override
  double computeMinIntrinsicHeight(double width) =>
      _dry(BoxConstraints(maxWidth: width)).size.height;
  @override
  double computeMaxIntrinsicHeight(double width) =>
      computeMinIntrinsicHeight(width);

  @override
  double? computeDistanceToActualBaseline(TextBaseline baseline) =>
      defaultComputeDistanceToFirstActualBaseline(baseline);

  @override
  bool hitTestChildren(BoxHitTestResult result, {required Offset position}) =>
      defaultHitTestChildren(result, position: position);

  @override
  void paint(PaintingContext context, Offset offset) =>
      defaultPaint(context, offset);
}

/// [child] after a bar at its start, or with neither bar nor indentation where that would leave less than [least].
class Quoted extends SingleChildRenderObjectWidget {
  const Quoted({
    super.key,
    required this.bar,
    required this.least,
    required super.child,
  });

  final Color bar;
  final double least;

  @override
  RenderQuoted createRenderObject(BuildContext context) =>
      RenderQuoted(bar, least, Directionality.of(context));

  @override
  void updateRenderObject(BuildContext context, RenderQuoted renderObject) {
    renderObject
      ..bar = bar
      ..least = least
      ..direction = Directionality.of(context)
      ..markNeedsLayout();
  }
}

class RenderQuoted extends RenderShiftedBox {
  RenderQuoted(this.bar, this.least, this.direction) : super(null);

  Color bar;
  double least;
  TextDirection direction;

  /// The indentation, and the width of the bar at its outer edge.
  static const _indent = 12.0, _thick = 3.0;

  double _inset(double width) => _fits(width, _indent, least) ? _indent : 0;

  BoxConstraints _within(BoxConstraints constraints) =>
      constraints.deflate(EdgeInsets.only(left: _inset(constraints.maxWidth)));

  Size _around(BoxConstraints constraints, Size child) => constraints.constrain(
    Size(child.width + _inset(constraints.maxWidth), child.height),
  );

  @override
  void performLayout() {
    child!.layout(_within(constraints), parentUsesSize: true);
    size = _around(constraints, child!.size);
    (child!.parentData! as BoxParentData).offset = Offset(
      direction == TextDirection.ltr ? _inset(constraints.maxWidth) : 0,
      0,
    );
  }

  @override
  Size computeDryLayout(BoxConstraints constraints) =>
      _around(constraints, child!.getDryLayout(_within(constraints)));
  @override
  double? computeDryBaseline(
    BoxConstraints constraints,
    TextBaseline baseline,
  ) => child!.getDryBaseline(_within(constraints), baseline);
  @override
  double computeMinIntrinsicWidth(double height) =>
      child!.getMinIntrinsicWidth(height);
  @override
  double computeMaxIntrinsicWidth(double height) =>
      child!.getMaxIntrinsicWidth(height) + _indent;
  @override
  double computeMinIntrinsicHeight(double width) =>
      child!.getMinIntrinsicHeight(math.max(0, width - _inset(width)));
  @override
  double computeMaxIntrinsicHeight(double width) =>
      child!.getMaxIntrinsicHeight(math.max(0, width - _inset(width)));

  @override
  void paint(PaintingContext context, Offset offset) {
    if (_inset(constraints.maxWidth) > 0) {
      final left = direction == TextDirection.ltr ? 0.0 : size.width - _thick;
      context.canvas.drawRect(
        offset + Offset(left, 0) & Size(_thick, size.height),
        Paint()..color = bar,
      );
    }
    super.paint(context, offset);
  }
}
