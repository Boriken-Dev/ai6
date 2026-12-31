import 'dart:math' as math;

import 'package:flutter/rendering.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'focus_ring.dart';
import 'shell_words.dart';
import 'tool_button.dart';

/// Badges, chips or tags on one line: those that fit, then "+N" for the rest, which a press unfolds in place.
class BadgeRow extends StatefulWidget {
  const BadgeRow({super.key, required this.children, this.spacing = 4});

  /// In the order of what counts most: the last are the first to go away.
  final List<Widget> children;

  /// Between two, and between two lines.
  final double spacing;

  @override
  State<BadgeRow> createState() => _BadgeRowState();
}

/// How many badges are drawn, and whether the button is.
typedef _Fit = ({int shown, bool button});

class _BadgeRowState extends State<BadgeRow> {
  late final _fit = ValueNotifier<_Fit>((
    shown: widget.children.length,
    button: true,
  ));
  bool _open = false;

  @override
  void dispose() {
    _fit.dispose();
    super.dispose();
  }

  void _fitted(_Fit fit) {
    if (mounted) _fit.value = fit;
  }

  Widget _button(BuildContext context) {
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
    final side = ToolButton.sizeOf(context);
    final radius = BorderRadius.circular(look.controlRadius);
    final count = widget.children.length;
    return ValueListenableBuilder(
      valueListenable: _fit,
      builder: (context, fit, _) {
        final rest = count - fit.shown;
        final label = _open ? words.showFewer : words.showMore(rest);
        return ExcludeFocus(
          excluding: !fit.button,
          // The tooltip is the button's name, as an icon button's is.
          child: Tooltip(
            message: label,
            child: FocusRing(
              radius: radius,
              child: TextButton(
                onPressed: () => setState(() => _open = !_open),
                style: TextButton.styleFrom(
                  foregroundColor: look.accent,
                  minimumSize: Size.square(side),
                  padding: const EdgeInsets.symmetric(horizontal: 6),
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  visualDensity: VisualDensity.standard,
                  shape: RoundedRectangleBorder(borderRadius: radius),
                ),
                child: ExcludeSemantics(
                  child: _open
                      ? Icon(
                          Icons.expand_less,
                          size: ToolButton.iconSizeOf(context),
                        )
                      // As wide as the most it may say, so that the count moves no badge.
                      : Stack(
                          alignment: Alignment.center,
                          children: [
                            Visibility(
                              visible: false,
                              maintainSize: true,
                              maintainAnimation: true,
                              maintainState: true,
                              child: Text('+$count'),
                            ),
                            Text('+$rest'),
                          ],
                        ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }

  @override
  Widget build(BuildContext context) => _Badges(
    open: _open,
    spacing: widget.spacing,
    direction: Directionality.of(context),
    onFit: _fitted,
    children: [
      for (final (index, child) in widget.children.indexed)
        ValueListenableBuilder(
          key: child.key,
          valueListenable: _fit,
          child: child,
          builder: (context, fit, child) =>
              ExcludeFocus(excluding: index >= fit.shown, child: child!),
        ),
      _button(context),
    ],
  );
}

/// The badges, then the button.
class _Badges extends MultiChildRenderObjectWidget {
  const _Badges({
    required this.open,
    required this.spacing,
    required this.direction,
    required this.onFit,
    required super.children,
  });

  final bool open;
  final double spacing;
  final TextDirection direction;
  final ValueChanged<_Fit> onFit;

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderBadges(open, spacing, direction, onFit);

  @override
  void updateRenderObject(BuildContext context, _RenderBadges renderObject) =>
      renderObject.set(open, spacing, direction);
}

class _Place extends ContainerBoxParentData<RenderBox> {
  bool shown = true;
}

class _RenderBadges extends RenderBox
    with
        ContainerRenderObjectMixin<RenderBox, _Place>,
        RenderBoxContainerDefaultsMixin<RenderBox, _Place> {
  _RenderBadges(this._open, this._spacing, this._direction, this.onFit);

  bool _open;
  double _spacing;
  TextDirection _direction;
  final ValueChanged<_Fit> onFit;

  void set(bool open, double spacing, TextDirection direction) {
    if (open == _open && spacing == _spacing && direction == _direction) return;
    _open = open;
    _spacing = spacing;
    _direction = direction;
    markNeedsLayout();
  }

  @override
  void setupParentData(RenderBox child) {
    if (child.parentData is! _Place) child.parentData = _Place();
  }

  /// The lines of what is drawn, by the children's place in the list, for [sizes] in a room [most] wide.
  List<List<int>> _lines(List<Size> sizes, double most) {
    final badges = sizes.length - 1, button = badges;
    final all = [for (var i = 0; i < badges; i++) i];
    var total = -_spacing;
    for (final i in all) {
      total += sizes[i].width + _spacing;
    }
    if (total <= most) return [all];
    if (!_open) {
      final line = <int>[];
      var used = sizes[button].width;
      for (final i in all) {
        used += sizes[i].width + _spacing;
        if (used > most) break;
        line.add(i);
      }
      return [line..add(button)];
    }
    final lines = <List<int>>[[]];
    var used = -_spacing;
    for (var i = 0; i <= button; i++) {
      used += sizes[i].width + _spacing;
      if (used > most && lines.last.isNotEmpty) {
        lines.add([]);
        used = sizes[i].width;
      }
      lines.last.add(i);
    }
    return lines;
  }

  Size _measure(
    List<List<int>> lines,
    List<Size> sizes,
    BoxConstraints constraints,
  ) {
    var width = 0.0, height = -_spacing;
    for (final line in lines) {
      var wide = -_spacing, high = 0.0;
      for (final i in line) {
        wide += sizes[i].width + _spacing;
        high = math.max(high, sizes[i].height);
      }
      width = math.max(width, wide);
      height += high + _spacing;
    }
    return constraints.constrain(Size(width, math.max(0, height)));
  }

  @override
  void performLayout() {
    final loose = BoxConstraints(maxWidth: constraints.maxWidth);
    final children = getChildrenAsList();
    final sizes = <Size>[];
    for (final child in children) {
      child.layout(loose, parentUsesSize: true);
      sizes.add(child.size);
      (child.parentData! as _Place).shown = false;
    }
    final lines = _lines(sizes, constraints.maxWidth);
    size = _measure(lines, sizes, constraints);
    var top = 0.0;
    for (final line in lines) {
      final high = line.fold(0.0, (most, i) => math.max(most, sizes[i].height));
      var start = 0.0;
      for (final i in line) {
        (children[i].parentData! as _Place)
          ..shown = true
          ..offset = Offset(
            _direction == TextDirection.ltr
                ? start
                : size.width - start - sizes[i].width,
            top + (high - sizes[i].height) / 2,
          );
        start += sizes[i].width + _spacing;
      }
      top += high + _spacing;
    }
    final button = (children.last.parentData! as _Place).shown;
    final drawn = lines.fold(0, (sum, line) => sum + line.length);
    final fit = (shown: button ? drawn - 1 : drawn, button: button);
    // After the frame: nothing is built again during a layout.
    WidgetsBinding.instance.addPostFrameCallback((_) => onFit(fit));
  }

  @override
  Size computeDryLayout(BoxConstraints constraints) {
    final loose = BoxConstraints(maxWidth: constraints.maxWidth);
    final sizes = [
      for (final child in getChildrenAsList()) child.getDryLayout(loose),
    ];
    return _measure(_lines(sizes, constraints.maxWidth), sizes, constraints);
  }

  @override
  double? computeDryBaseline(
    BoxConstraints constraints,
    TextBaseline baseline,
  ) {
    final loose = BoxConstraints(maxWidth: constraints.maxWidth);
    final children = getChildrenAsList();
    final sizes = [for (final child in children) child.getDryLayout(loose)];
    final line = _lines(sizes, constraints.maxWidth).first;
    final high = line.fold(0.0, (most, i) => math.max(most, sizes[i].height));
    for (final i in line) {
      final at = children[i].getDryBaseline(loose, baseline);
      if (at != null) return at + (high - sizes[i].height) / 2;
    }
    return null;
  }

  @override
  double computeMinIntrinsicWidth(double height) =>
      lastChild?.getMaxIntrinsicWidth(height) ?? 0;

  @override
  double computeMaxIntrinsicWidth(double height) {
    final children = getChildrenAsList();
    var width = -_spacing;
    for (final child in children.take(children.length - 1)) {
      width += child.getMaxIntrinsicWidth(height) + _spacing;
    }
    return math.max(0, width);
  }

  @override
  double computeMinIntrinsicHeight(double width) =>
      computeDryLayout(BoxConstraints(maxWidth: width)).height;

  @override
  double computeMaxIntrinsicHeight(double width) =>
      computeMinIntrinsicHeight(width);

  Iterable<RenderBox> get _drawn =>
      getChildrenAsList().where((child) => (child.parentData! as _Place).shown);

  @override
  double? computeDistanceToActualBaseline(TextBaseline baseline) {
    for (final child in _drawn) {
      final at = child.getDistanceToActualBaseline(baseline);
      if (at != null) return at + (child.parentData! as _Place).offset.dy;
    }
    return null;
  }

  @override
  void paint(PaintingContext context, Offset offset) {
    for (final child in _drawn) {
      context.paintChild(child, offset + (child.parentData! as _Place).offset);
    }
  }

  @override
  bool hitTestChildren(BoxHitTestResult result, {required Offset position}) {
    for (final child in _drawn.toList().reversed) {
      final hit = result.addWithPaintOffset(
        offset: (child.parentData! as _Place).offset,
        position: position,
        hitTest: (result, at) => child.hitTest(result, position: at),
      );
      if (hit) return true;
    }
    return false;
  }

  @override
  void visitChildrenForSemantics(RenderObjectVisitor visitor) =>
      _drawn.forEach(visitor);
}
