// A line of the app's buttons whose words are on the line of the text above: a text button's own side is outside it.
// caney's own: no library exports it.
import 'dart:math' as math;

import 'package:flutter/rendering.dart';
import 'package:material_ui/material_ui.dart';

/// [child] with [start] and [end] left empty beside it. A text button's words at one of its sides take that room up, so
/// that they begin, or end, where other text does.
class ButtonLine extends StatelessWidget {
  const ButtonLine({
    super.key,
    required this.start,
    required this.end,
    required this.child,
  });

  /// At each side of a text button's words, here.
  static const double side = 8;

  final double start, end;
  final Widget child;

  /// [child] with its text buttons [side] wide at each side and no wider than their words.
  static Widget buttons(BuildContext context, Widget child) {
    final own = TextButtonTheme.of(context).style ?? const ButtonStyle();
    final builder = own.foregroundBuilder;
    return TextButtonTheme(
      data: TextButtonThemeData(
        style: own.copyWith(
          padding: const WidgetStatePropertyAll(
            EdgeInsets.symmetric(horizontal: side),
          ),
          minimumSize: WidgetStatePropertyAll(
            Size(0, own.minimumSize?.resolve({})?.height ?? 40),
          ),
          foregroundBuilder: (context, states, child) => _Words(
            child:
                builder?.call(context, states, child) ??
                child ??
                const SizedBox(),
          ),
        ),
      ),
      child: child,
    );
  }

  @override
  Widget build(BuildContext context) => _Line(
    start: start,
    end: end,
    direction: Directionality.of(context),
    child: buttons(context, child),
  );
}

/// What a text button says, so that the line finds it.
class _Words extends SingleChildRenderObjectWidget {
  const _Words({required super.child});

  @override
  RenderObject createRenderObject(BuildContext context) => _RenderWords();
}

class _RenderWords extends RenderProxyBox {
  /// The size of the last layout, which the line above may not ask a descendant for.
  Size extent = Size.zero;

  @override
  void performLayout() {
    super.performLayout();
    extent = size;
  }
}

class _Line extends SingleChildRenderObjectWidget {
  const _Line({
    required this.start,
    required this.end,
    required this.direction,
    required super.child,
  });

  final double start, end;
  final TextDirection direction;

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderLine(start, end, direction);

  @override
  void updateRenderObject(BuildContext context, _RenderLine renderObject) =>
      renderObject.set(start, end, direction);
}

class _RenderLine extends RenderShiftedBox {
  _RenderLine(this._start, this._end, this._direction) : super(null);

  double _start, _end;
  TextDirection _direction;

  void set(double start, double end, TextDirection direction) {
    if (start == _start && end == _end && direction == _direction) return;
    _start = start;
    _end = end;
    _direction = direction;
    markNeedsLayout();
  }

  double get _beside => _start + _end;

  double _wide(double Function(RenderBox child) of) =>
      child == null ? _beside : of(child!) + _beside;

  double _high(double width, double Function(RenderBox, double) of) =>
      child == null ? 0 : of(child!, math.max(0, width - _beside));

  @override
  double computeMinIntrinsicWidth(double height) =>
      _wide((child) => child.getMinIntrinsicWidth(height));

  @override
  double computeMaxIntrinsicWidth(double height) =>
      _wide((child) => child.getMaxIntrinsicWidth(height));

  @override
  double computeMinIntrinsicHeight(double width) =>
      _high(width, (child, room) => child.getMinIntrinsicHeight(room));

  @override
  double computeMaxIntrinsicHeight(double width) =>
      _high(width, (child, room) => child.getMaxIntrinsicHeight(room));

  @override
  Size computeDryLayout(BoxConstraints constraints) {
    final size =
        child?.getDryLayout(
          constraints.deflate(EdgeInsets.only(left: _beside)),
        ) ??
        Size.zero;
    return constraints.constrain(Size(size.width + _beside, size.height));
  }

  @override
  void performLayout() {
    final child = this.child;
    if (child == null) {
      size = constraints.constrain(Size(_beside, 0));
      return;
    }
    void lay(double beside) => child.layout(
      constraints.deflate(EdgeInsets.only(left: beside)),
      parentUsesSize: true,
    );
    lay(_beside);
    var start = _start, end = _end;
    final words = <Rect>[];
    // Whether it says something outside its text buttons.
    var more = false;
    void visit(RenderObject object) {
      if (object is _RenderWords) {
        words.add(
          MatrixUtils.transformRect(
            object.getTransformTo(child),
            Offset.zero & object.extent,
          ),
        );
      } else {
        more = more || object is RenderParagraph;
        object.visitChildren(visit);
      }
    }

    visit(child);
    for (final at in words) {
      // Moving the line moves all of it: where it says more, only a button in a line of its own may.
      if (more && (at.center.dy - child.size.height / 2).abs() > 4) continue;
      final before = _direction == TextDirection.ltr
          ? at.left
          : child.size.width - at.right;
      final after = child.size.width - before - at.width;
      // A button's side, not a button that stands further in.
      if (before <= 3 * ButtonLine.side) {
        start = math.min(start, math.max(0, _start - before));
      }
      if (after <= 3 * ButtonLine.side) {
        end = math.min(end, math.max(0, _end - after));
      }
    }
    if (start + end != _beside) lay(start + end);
    (child.parentData! as BoxParentData).offset = Offset(
      _direction == TextDirection.ltr ? start : end,
      0,
    );
    size = constraints.constrain(
      Size(child.size.width + start + end, child.size.height),
    );
  }
}
