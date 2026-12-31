import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'id_rows.dart';

/// The text field [node] is the focus of, or null.
EditableTextState? fieldOf(FocusNode? node) => node?.context?.mounted ?? false
    ? node!.context!.findAncestorStateOfType<EditableTextState>()
    : null;

/// Whether the control of [node] asked for the focus by `autofocus`: a text field says it on its `EditableText`.
bool asksFocus(FocusNode node) => switch (node.context) {
  null => false,
  BuildContext(widget: Focus(autofocus: true)) => true,
  final context =>
    context.findAncestorWidgetOfExactType<EditableText>()?.autofocus ?? false,
};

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

/// Of what is seen of [nodes] under [from]: what is least to the side in the row at the top. Null where anything there is in
/// line with [from].
FocusNode? inTopRowBelow(FocusNode from, Iterable<FocusNode> nodes) {
  final start = placeOf(from);
  final below = <({FocusNode node, Rect at, double aside})>[];
  for (final node in nodes) {
    if (entryOf([node]) == null) continue;
    final at = seenPlace(node, from: from, place: placeInRow);
    if (at.isEmpty || at.center.dy < start.bottom) continue;
    final aside = _apart(start.left, start.right, at.left, at.right);
    if (aside == 0) return null;
    below.add((node: node, at: at, aside: aside));
  }
  if (below.isEmpty) return null;
  final top = below.reduce((a, b) => b.at.top < a.at.top ? b : a).at;
  return below
      .where((each) => each.at.top < top.bottom)
      .reduce((a, b) => b.aside < a.aside ? b : a)
      .node;
}

/// How far two stretches are from being level: zero where they overlap. Two that only touch are a row above and a row below.
double _apart(double start, double end, double from, double to) {
  final gap = math.max(from - end, start - to);
  return gap < 0 ? 0 : gap + 1;
}

/// What the scroll views around [context] show, the nearest first: each as far out as one around [from] too, which the
/// focus takes along.
List<Rect> _views(BuildContext? context, FocusNode? from) {
  ScrollableState? around(BuildContext? context) =>
      context == null || !context.mounted ? null : Scrollable.maybeOf(context);
  final shared = <ScrollableState>{};
  for (
    var view = around(from?.context);
    view != null;
    view = around(view.context)
  ) {
    shared.add(view);
  }
  final shown = <Rect>[];
  for (
    var view = around(context);
    view != null && !shared.contains(view);
    view = around(view.context)
  ) {
    final box = view.context.findRenderObject();
    if (box is RenderBox && box.hasSize) {
      shown.add(
        MatrixUtils.transformRect(
          box.getTransformTo(null),
          Offset.zero & box.size,
        ),
      );
    }
  }
  return shown;
}

/// Where [node] is seen by one who goes to it from [from]: its [place] less what scroll views that are not around [from]
/// too have scrolled away. Empty where that is all of it.
Rect seenPlace(
  FocusNode node, {
  FocusNode? from,
  Rect Function(FocusNode) place = placeOf,
}) {
  if (!(node.context?.mounted ?? false)) return Rect.zero;
  final views = _views(node.context, from);
  Rect cut(Rect at) => views.fold(at, (at, view) => at.intersect(view));
  final own = cut(placeOf(node));
  return own.width < .5 || own.height < .5 ? Rect.zero : cut(place(node));
}

/// Whether a scroll view that is not around [from] too cuts any of [node] off.
bool isCutOff(FocusNode node, FocusNode from) {
  if (!(node.context?.mounted ?? false)) return false;
  final at = placeOf(node);
  return _views(node.context, from).any(
    (view) =>
        at.left < view.left - .5 ||
        at.top < view.top - .5 ||
        at.right > view.right + .5 ||
        at.bottom > view.bottom + .5,
  );
}

/// [nearestTo] from [from] of what is seen.
FocusNode? nearestSeen(
  FocusNode from,
  Iterable<FocusNode> nodes,
  TraversalDirection direction, {
  Rect? beyond,
}) => nearestTo(
  placeOf(from),
  nodes,
  direction,
  beyond: beyond,
  place: (node) => seenPlace(node, from: from),
);

/// Of those among [nodes] that are scrolled wholly out of sight, in a view that lies [direction] from [from]: the one that
/// is the least way from being seen. For where nothing that is seen lies that way.
FocusNode? nearestScrolledAway(
  FocusNode from,
  Iterable<FocusNode> nodes,
  TraversalDirection direction,
) {
  final start = placeOf(from);
  FocusNode? best;
  (double, double)? least;
  for (final node in nodes) {
    if (entryOf([node]) == null || !seenPlace(node, from: from).isEmpty) {
      continue;
    }
    final at = placeOf(node);
    if (at.isEmpty) continue;
    // Where it comes into sight.
    final edge = _views(node.context, from).fold(
      at.center,
      (point, view) => Offset(
        point.dx.clamp(view.left, view.right),
        point.dy.clamp(view.top, view.bottom),
      ),
    );
    final (lies, aside) = switch (direction) {
      TraversalDirection.up => (edge.dy <= start.top, edge.dx),
      TraversalDirection.down => (edge.dy >= start.bottom, edge.dx),
      TraversalDirection.left => (edge.dx <= start.left, edge.dy),
      TraversalDirection.right => (edge.dx >= start.right, edge.dy),
    };
    if (!lies) continue;
    final upright =
        direction == TraversalDirection.up ||
        direction == TraversalDirection.down;
    final key = (
      (at.center - edge).distance,
      (aside - (upright ? start.center.dx : start.center.dy)).abs(),
    );
    if (least == null ||
        key.$1 < least.$1 ||
        key.$1 == least.$1 && key.$2 < least.$2) {
      (best, least) = (node, key);
    }
  }
  return best;
}
