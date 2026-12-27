import 'dart:math' as math;

import 'package:flutter/rendering.dart';
import 'package:flutter/widgets.dart';

enum LineSlot { start, main, rest, end, close }

/// [main] with [end] at the end of its first line where [main] keeps its size beside it, and under all the rest where it
/// does not. [start] and [close] are beside [main]'s first line always, [rest] under it.
///
/// It is as wide as it may be, and measures [main] by laying it out: one that takes all the width it gets has [end]
/// under it.
class LineEnd extends SlottedMultiChildRenderObjectWidget<LineSlot, RenderBox> {
  const LineEnd({
    super.key,
    this.start,
    required this.main,
    this.rest,
    this.end,
    this.close,
    this.gap = 8,
    this.lead = 0,
    this.firstLine,
  });

  final Widget? start, rest, end, close;
  final Widget main;

  /// The room between [main] and [end].
  final double gap;

  /// The room above [main], which what is beside its first line may reach into.
  final double lead;

  /// The height of [main]'s first line; null for the whole of it.
  final double? firstLine;

  @override
  Iterable<LineSlot> get slots => LineSlot.values;

  @override
  Widget? childForSlot(LineSlot slot) => switch (slot) {
    LineSlot.start => start,
    LineSlot.main => main,
    LineSlot.rest => rest,
    LineSlot.end => end,
    LineSlot.close => close,
  };

  @override
  // ignore: library_private_types_in_public_api
  _RenderLineEnd createRenderObject(BuildContext context) =>
      _RenderLineEnd(gap, lead, firstLine, Directionality.of(context));

  @override
  void updateRenderObject(
    BuildContext context,
    // ignore: library_private_types_in_public_api
    _RenderLineEnd renderObject,
  ) => renderObject.set(gap, lead, firstLine, Directionality.of(context));
}

class _RenderLineEnd extends RenderBox
    with SlottedContainerRenderObjectMixin<LineSlot, RenderBox> {
  _RenderLineEnd(this._gap, this._lead, this._firstLine, this._direction);

  double _gap, _lead;
  double? _firstLine;
  TextDirection _direction;

  void set(double gap, double lead, double? firstLine, TextDirection way) {
    if ((gap, lead, firstLine, way) == (_gap, _lead, _firstLine, _direction)) {
      return;
    }
    _gap = gap;
    _lead = lead;
    _firstLine = firstLine;
    _direction = way;
    markNeedsLayout();
  }

  RenderBox get _main => childForSlot(LineSlot.main)!;

  @override
  Iterable<RenderBox> get children => [
    for (final slot in LineSlot.values) ?childForSlot(slot),
  ];

  /// The size of it all, and where each child is, given to [place].
  Size _lay(
    double width,
    ChildLayouter lay, [
    void Function(RenderBox child, Offset at)? place,
  ]) {
    final start = childForSlot(LineSlot.start);
    final rest = childForSlot(LineSlot.rest);
    final end = childForSlot(LineSlot.end);
    final close = childForSlot(LineSlot.close);
    Size sized(RenderBox? child, double most) => child == null
        ? Size.zero
        : lay(child, BoxConstraints(maxWidth: math.max(0, most)));
    void put(RenderBox? child, Size size, double from, double top) {
      if (child == null || place == null) return;
      place(child, switch (_direction) {
        TextDirection.ltr => Offset(from, top),
        TextDirection.rtl => Offset(width - from - size.width, top),
      });
    }

    final startSize = sized(start, width);
    final closeSize = sized(close, width - startSize.width);
    final endSize = sized(end, width);
    final room = width - startSize.width - closeSize.width;
    final mainSize = sized(_main, room);
    final beside =
        end != null && mainSize.width + _gap + endSize.width <= room + .01;

    final line = math.min(_firstLine ?? mainSize.height, mainSize.height);
    var middle = _lead + line / 2;
    final besides = [startSize, closeSize, if (beside) endSize];
    for (final each in besides) {
      middle = math.max(middle, each.height / 2);
    }
    final top = middle - line / 2;
    var bottom = top + mainSize.height;
    for (final each in besides) {
      bottom = math.max(bottom, middle + each.height / 2);
    }
    put(start, startSize, 0, middle - startSize.height / 2);
    put(_main, mainSize, startSize.width, top);
    put(
      close,
      closeSize,
      width - closeSize.width,
      middle - closeSize.height / 2,
    );
    final restSize = sized(rest, width - startSize.width);
    put(rest, restSize, startSize.width, bottom);
    bottom += restSize.height;
    if (beside) {
      put(
        end,
        endSize,
        width - closeSize.width - endSize.width,
        middle - endSize.height / 2,
      );
    } else {
      put(end, endSize, width - endSize.width, bottom);
      bottom += endSize.height;
    }
    return Size(width, bottom);
  }

  double _widthIn(BoxConstraints constraints) => constraints.hasBoundedWidth
      ? constraints.maxWidth
      : constraints.constrainWidth(getMaxIntrinsicWidth(double.infinity));

  @override
  void performLayout() {
    size = constraints.constrain(
      _lay(
        _widthIn(constraints),
        ChildLayoutHelper.layoutChild,
        (child, at) => (child.parentData! as BoxParentData).offset = at,
      ),
    );
  }

  @override
  Size computeDryLayout(BoxConstraints constraints) => constraints.constrain(
    _lay(_widthIn(constraints), ChildLayoutHelper.dryLayoutChild),
  );

  double _of(LineSlot slot, double Function(RenderBox child) width) =>
      switch (childForSlot(slot)) {
        final child? => width(child),
        null => 0,
      };

  @override
  double computeMinIntrinsicWidth(double height) {
    double least(LineSlot slot) =>
        _of(slot, (each) => each.getMinIntrinsicWidth(double.infinity));
    final start = least(LineSlot.start);
    return [
      start + least(LineSlot.main) + least(LineSlot.close),
      start + least(LineSlot.rest),
      least(LineSlot.end),
    ].reduce(math.max);
  }

  @override
  double computeMaxIntrinsicWidth(double height) {
    double most(LineSlot slot) =>
        _of(slot, (each) => each.getMaxIntrinsicWidth(double.infinity));
    final start = most(LineSlot.start), end = most(LineSlot.end);
    return math.max(
      start +
          most(LineSlot.main) +
          (end > 0 ? _gap + end : 0) +
          most(LineSlot.close),
      start + most(LineSlot.rest),
    );
  }

  @override
  double computeMinIntrinsicHeight(double width) =>
      getDryLayout(BoxConstraints(maxWidth: width)).height;

  @override
  double computeMaxIntrinsicHeight(double width) =>
      computeMinIntrinsicHeight(width);

  @override
  double? computeDistanceToActualBaseline(TextBaseline baseline) {
    final own = _main.getDistanceToActualBaseline(baseline);
    if (own == null) return null;
    return own + (_main.parentData! as BoxParentData).offset.dy;
  }

  @override
  void paint(PaintingContext context, Offset offset) {
    for (final child in children) {
      context.paintChild(
        child,
        offset + (child.parentData! as BoxParentData).offset,
      );
    }
  }

  @override
  bool hitTestChildren(BoxHitTestResult result, {required Offset position}) {
    for (final child in children) {
      final hit = result.addWithPaintOffset(
        offset: (child.parentData! as BoxParentData).offset,
        position: position,
        hitTest: (result, at) => child.hitTest(result, position: at),
      );
      if (hit) return true;
    }
    return false;
  }
}
