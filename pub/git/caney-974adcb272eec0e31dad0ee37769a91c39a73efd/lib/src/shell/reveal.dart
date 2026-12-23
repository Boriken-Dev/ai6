import 'dart:math' as math;

import 'package:flutter/rendering.dart';
import 'package:material_ui/material_ui.dart';

/// Scrolls [scroll] as little as brings the whole of [row] into view, with [margin] beyond it, and not at all when it is there.
///
/// [first] and [last] name the ends of the list: they show what stands before and after the rows too, such as a heading.
void revealRow(
  ScrollController scroll,
  BuildContext? row, {
  double margin = 8,
  bool first = false,
  bool last = false,
}) {
  final box = row?.findRenderObject();
  if (box is! RenderBox || !box.hasSize || !scroll.hasClients) return;
  final view = RenderAbstractViewport.maybeOf(box);
  if (view == null) return;
  final position = scroll.position;
  // The offsets at which the row meets the leading edge and the trailing one.
  final leading = first
      ? position.minScrollExtent
      : view.getOffsetToReveal(box, 0).offset - margin;
  final trailing = last
      ? position.maxScrollExtent
      : view.getOffsetToReveal(box, 1).offset + margin;
  var to = position.pixels;
  if (to < trailing) to = trailing;
  if (to > leading) to = leading;
  to = math.min(
    math.max(to, position.minScrollExtent),
    position.maxScrollExtent,
  );
  if (to != position.pixels) position.jumpTo(to);
}
