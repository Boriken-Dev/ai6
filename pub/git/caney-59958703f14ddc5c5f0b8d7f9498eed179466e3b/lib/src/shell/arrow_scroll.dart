// Text has nothing in it to go to, so arrows scroll it.
import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'edges.dart';

/// Whether the next thing that way in the same scrollable is out of sight, with more than one step before it.
bool isFarAway(FocusNode from, TraversalDirection direction) {
  final around = Scrollable.maybeOf(from.context!);
  final view = around?.context.findRenderObject();
  if (around == null || view is! RenderBox || !_isAlong(around, direction)) {
    return false;
  }
  final next = nearestTo(
    placeOf(from),
    from.nearestScope!.traversalDescendants.where(
      (node) => node != from && Scrollable.maybeOf(node.context!) == around,
    ),
    direction,
  );
  if (next == null) return false;
  final seen = view.localToGlobal(Offset.zero) & view.size;
  return switch (direction) {
        TraversalDirection.up => seen.top - placeOf(next).bottom,
        TraversalDirection.down => placeOf(next).top - seen.bottom,
        TraversalDirection.left => seen.left - placeOf(next).right,
        TraversalDirection.right => placeOf(next).left - seen.right,
      } >
      _step(around.position);
}

/// Notes where the views around [nodes] are scrolled to, and gives what scrolls them back there.
void Function() holdScrolls(Iterable<FocusNode> nodes) {
  final held = <ScrollPosition, double>{};
  for (final node in nodes) {
    for (
      var view = Scrollable.maybeOf(node.context!);
      view != null;
      view = Scrollable.maybeOf(view.context)
    ) {
      if (view.position.hasPixels) held[view.position] = view.position.pixels;
    }
  }
  return () => held.forEach((position, pixels) {
    if (position.pixels != pixels) position.jumpTo(pixels);
  });
}

/// Brings all of [node] into view, a range as one, and the [ArrowRow] it is in. What is larger than a view is shown from
/// its top, or its left; [node] itself comes last, in view where its row does not fit.
void reveal(FocusNode node) {
  for (final context in [ArrowRow.of(node), rangeOf(node) ?? node.context]) {
    if (context == null || !context.mounted) continue;
    for (final policy in const [
      ScrollPositionAlignmentPolicy.keepVisibleAtEnd,
      ScrollPositionAlignmentPolicy.keepVisibleAtStart,
    ]) {
      unawaited(Scrollable.ensureVisible(context, alignmentPolicy: policy));
    }
  }
}

/// Scrolls what [from] is in a step that way, the nearest first. False where none of it goes further.
bool scrollAround(FocusNode from, TraversalDirection direction) {
  for (
    var each = Scrollable.maybeOf(from.context!);
    each != null;
    each = Scrollable.maybeOf(each.context)
  ) {
    if (_scroll(each, direction)) return true;
  }
  return false;
}

/// Scrolls text beside [from], in the same scope.
bool scrollBeside(FocusNode from, TraversalDirection direction) {
  final scope = from.nearestScope;
  if (scope?.context == null) return false;
  final taken = {
    for (final node in scope!.traversalDescendants)
      if (node is! FocusScopeNode) Scrollable.maybeOf(node.context!),
  };
  return scrollIn(scope.context!, direction, except: taken);
}

/// Scrolls what is scrolled below [context], the largest first.
bool scrollIn(
  BuildContext context,
  TraversalDirection direction, {
  Set<ScrollableState?> except = const {},
}) =>
    _scrollables(context)
        .where((each) => !except.contains(each))
        .any((each) => _scroll(each, direction));

/// Whether anything below [context] is longer than what is seen of it.
bool scrolls(BuildContext context) => _scrollables(context).any(
  (each) =>
      each.position.hasContentDimensions &&
      each.position is! PageMetrics &&
      each.position.maxScrollExtent - each.position.minScrollExtent > _margin,
);

double _step(ScrollPosition position) => position.viewportDimension / 3;

bool _isAlong(ScrollableState each, TraversalDirection direction) =>
    each.position.hasContentDimensions &&
    each.position is! PageMetrics &&
    each.position.physics.allowUserScrolling &&
    axisDirectionToAxis(each.axisDirection) ==
        switch (direction) {
          TraversalDirection.up || TraversalDirection.down => Axis.vertical,
          _ => Axis.horizontal,
        };

/// Scrolls [each] a step that way. False at its end.
bool _scroll(ScrollableState each, TraversalDirection direction) {
  if (!_isAlong(each, direction)) return false;
  final position = each.position;
  final onward =
      axisDirectionIsReversed(each.axisDirection) !=
      (direction == TraversalDirection.down ||
          direction == TraversalDirection.right);
  final left = onward ? position.extentAfter : position.extentBefore;
  if (left < 1) return false;
  final step = math.min(left, _step(position));
  final to = position.pixels + (onward ? step : -step);
  // The margin of a list is no step of its own.
  if (left <= _margin) {
    position.jumpTo(to);
    return false;
  }
  if (MediaQuery.maybeDisableAnimationsOf(each.context) ?? false) {
    position.jumpTo(to);
  } else {
    unawaited(
      position.animateTo(
        to,
        duration: const Duration(milliseconds: 100),
        curve: Curves.easeOut,
      ),
    );
  }
  return true;
}

const _margin = 40.0;

List<ScrollableState> _scrollables(BuildContext context) {
  final found = <(ScrollableState, double)>[];
  void look(Element element) {
    switch (element.widget) {
      case ExcludeFocus(excluding: true) || Offstage(offstage: true):
        return;
      case Scrollable():
        final box = element.findRenderObject();
        if (box is RenderBox && box.hasSize) {
          found.add((
            (element as StatefulElement).state as ScrollableState,
            box.size.width * box.size.height,
          ));
        }
    }
    element.visitChildren(look);
  }

  (context as Element).visitChildren(look);
  found.sort((a, b) => b.$2.compareTo(a.$2));
  return [for (final (each, _) in found) each];
}
