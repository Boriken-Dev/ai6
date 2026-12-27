import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'id_rows.dart';

/// The text field [node] is the focus of, or null.
EditableTextState? fieldOf(FocusNode? node) => node?.context?.mounted ?? false
    ? node!.context!.findAncestorStateOfType<EditableTextState>()
    : null;

/// The `RangeSlider` [node] is the focus of an end of, or null.
Element? rangeOf(FocusNode node) {
  final context = node.context;
  if (context == null || !context.mounted) return null;
  Element? range;
  context.visitAncestorElements((element) {
    if (element.widget is RangeSlider) range = element;
    return range == null;
  });
  return range;
}

/// Where [node] is seen. The focus of each end of a range is a point at its start: the whole range stands for it.
Rect placeOf(FocusNode node) {
  final at = node.rect;
  if (!at.isEmpty) return at;
  final box = rangeOf(node)?.findRenderObject();
  return box is RenderBox && box.hasSize
      ? MatrixUtils.transformRect(
          box.getTransformTo(null),
          Offset.zero & box.size,
        )
      : at;
}

/// Up and down come to what is in it as if it were as wide as it is: a row with its control at the end is not passed by from
/// above its start.
class ArrowRow extends StatelessWidget {
  const ArrowRow({super.key, required this.child});

  final Widget child;

  static Element? of(FocusNode node) {
    final context = node.context;
    if (context == null || !context.mounted) return null;
    Element? row;
    context.visitAncestorElements((element) {
      if (element.widget is ArrowRow) row = element;
      return row == null;
    });
    return row;
  }

  @override
  Widget build(BuildContext context) => child;
}

/// [placeOf], as wide as the [ArrowRow] it is in.
Rect placeInRow(FocusNode node) {
  final at = placeOf(node);
  final box = ArrowRow.of(node)?.findRenderObject();
  if (at.isEmpty || box is! RenderBox || !box.hasSize) return at;
  final row = MatrixUtils.transformRect(
    box.getTransformTo(null),
    Offset.zero & box.size,
  );
  return Rect.fromLTRB(
    math.min(at.left, row.left),
    at.top,
    math.max(at.right, row.right),
    at.bottom,
  );
}

/// Whether no page lies over [context]: none on its navigator, nor on one around that.
bool isInFront(BuildContext context) {
  for (
    BuildContext? at = context;
    at != null;
    at = at.findAncestorStateOfType<NavigatorState>()?.context
  ) {
    if (!(ModalRoute.isCurrentOf(at) ?? true)) return false;
  }
  return true;
}

/// What has the focus next as it comes among [nodes]: what [last] had it there, else the rows one of which is chosen, else the
/// first that is read. Null with nothing there that takes it, or with [only] where [last] is not there.
FocusNode? entryOf(
  Iterable<FocusNode> nodes, {
  FocusNode? last,
  bool only = false,
}) {
  final open = [
    for (final node in nodes)
      if (node is! FocusScopeNode &&
          // A node that was removed keeps its context, which may then be asked nothing.
          (node.context?.mounted ?? false) &&
          node.canRequestFocus &&
          !node.skipTraversal &&
          // Below a sheet or a menu.
          (ModalRoute.of(node.context!)?.isCurrent ?? true))
        node,
  ];
  if (open.isEmpty) return null;
  if (last != null && open.contains(last)) return last;
  if (only) return null;
  for (final node in open) {
    if (IdRowsState.isAtChosen(node)) return node;
  }
  return ReadingOrderTraversalPolicy.sort(open).first;
}

/// What had the focus last in [scope], through the scopes within it.
FocusNode? lastIn(FocusScopeNode scope) {
  FocusNode? at = scope.focusedChild;
  while (at is FocusScopeNode) {
    at = at.focusedChild;
  }
  return at;
}

/// The nearest of [nodes] that way from [from], with what is level with it before what is not. Only what lies [beyond], all of [from] by
/// default.
FocusNode? nearestTo(
  Rect from,
  Iterable<FocusNode> nodes,
  TraversalDirection direction, {
  Rect? beyond,
  Rect Function(FocusNode) place = placeOf,
}) {
  final edge = beyond ?? from;
  FocusNode? best;
  (double, double)? least;
  for (final node in nodes) {
    if (entryOf([node]) == null) continue;
    final at = place(node), middle = at.center;
    final (lies, away, aside) = switch (direction) {
      TraversalDirection.up => (
        middle.dy <= edge.top,
        from.top - at.bottom,
        _apart(from.left, from.right, at.left, at.right),
      ),
      TraversalDirection.down => (
        middle.dy >= edge.bottom,
        at.top - from.bottom,
        _apart(from.left, from.right, at.left, at.right),
      ),
      TraversalDirection.left => (
        middle.dx <= edge.left,
        from.left - at.right,
        _apart(from.top, from.bottom, at.top, at.bottom),
      ),
      TraversalDirection.right => (
        middle.dx >= edge.right,
        at.left - from.right,
        _apart(from.top, from.bottom, at.top, at.bottom),
      ),
    };
    if (!lies || at.isEmpty) continue;
    if (least == null ||
        aside < least.$1 ||
        aside == least.$1 && away < least.$2) {
      (best, least) = (node, (aside, away));
    }
  }
  return best;
}

/// How far two stretches are from being level: zero where they overlap. Two that only touch are a row above and a row below.
double _apart(double start, double end, double from, double to) {
  final gap = math.max(from - end, start - to);
  return gap < 0 ? 0 : gap + 1;
}

/// Whether any of [node] is seen in what it is scrolled in.
bool isInView(FocusNode node) {
  if (node.context == null) return false;
  final view = Scrollable.maybeOf(node.context!)?.context.findRenderObject();
  if (view is! RenderBox || !view.hasSize) return true;
  return (view.localToGlobal(Offset.zero) & view.size).overlaps(placeOf(node));
}
