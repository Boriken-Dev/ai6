import 'package:flutter/rendering.dart';
import 'package:flutter/widgets.dart';

/// The room a picture stands in, the same before and after it loads: each side is the one asked for, else all the
/// constraints give, else (with no bound) the other side's, else 48. [onSize] is told from layout.
///
/// A render object of its own, not a `LayoutBuilder`, so a picture can be asked for its intrinsic size (in a dialog).
class PictureBox extends SingleChildRenderObjectWidget {
  const PictureBox({
    super.key,
    required this.width,
    required this.height,
    required this.onSize,
    required Widget super.child,
  });

  final double? width;
  final double? height;
  final ValueChanged<Size> onSize;

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderPictureBox(width, height, onSize);

  @override
  void updateRenderObject(BuildContext context, RenderObject renderObject) =>
      (renderObject as _RenderPictureBox)
        ..onSize = onSize
        ..ask(width, height);
}

class _RenderPictureBox extends RenderProxyBox {
  _RenderPictureBox(this._width, this._height, this.onSize);

  static const double _none = 48;

  double? _width;
  double? _height;
  ValueChanged<Size> onSize;

  void ask(double? width, double? height) {
    if (width == _width && height == _height) return;
    _width = width;
    _height = height;
    markNeedsLayout();
  }

  Size _sizeFor(BoxConstraints constraints) {
    final asked = BoxConstraints.tightFor(
      width: _width,
      height: _height,
    ).enforce(constraints);
    final width = asked.hasBoundedWidth ? asked.maxWidth : null;
    final height = asked.hasBoundedHeight ? asked.maxHeight : null;
    return constraints.constrain(
      Size(width ?? height ?? _none, height ?? width ?? _none),
    );
  }

  @override
  void performLayout() {
    size = _sizeFor(constraints);
    child?.layout(BoxConstraints.tight(size));
    onSize(size);
  }

  @override
  Size computeDryLayout(BoxConstraints constraints) => _sizeFor(constraints);

  @override
  double? computeDryBaseline(
    BoxConstraints constraints,
    TextBaseline baseline,
  ) => null;

  // A side by the rule of the layout, [other] being the other side as it is bounded.
  static double _side(double? own, double? asked, double other) =>
      own ?? asked ?? (other.isFinite ? other : _none);

  @override
  double computeMinIntrinsicWidth(double height) =>
      _side(_width, _height, height);

  @override
  double computeMaxIntrinsicWidth(double height) =>
      _side(_width, _height, height);

  @override
  double computeMinIntrinsicHeight(double width) =>
      _side(_height, _width, width);

  @override
  double computeMaxIntrinsicHeight(double width) =>
      _side(_height, _width, width);
}
