import 'package:flutter/rendering.dart';
import 'package:flutter/widgets.dart';

import '../shell/kept_alive.dart';
import 'watch.dart';

/// Where what [context] draws is, by [margin] around its view and every scrolled view around it. Asked after a frame's
/// layout.
PicturePlace placeOfPicture(BuildContext context, double margin) {
  const away = PicturePlace.away;
  if (!Visibility.of(context) ||
      !KeptAlive.shownOf(context) ||
      !TickerMode.valuesOf(context).enabled) {
    return away;
  }
  final box = context.findRenderObject();
  if (box is! RenderBox || !box.attached || !box.hasSize || box.size.isEmpty) {
    return away;
  }
  Rect placed(RenderBox of, [RenderObject? in_]) =>
      MatrixUtils.transformRect(of.getTransformTo(in_), Offset.zero & of.size);

  // Far out of the view it scrolls in, as most of a long list is, it need not be followed to the screen.
  for (var parent = box.parent; parent != null; parent = parent.parent) {
    if (parent is! RenderAbstractViewport || parent is! RenderBox) continue;
    final view = parent as RenderBox;
    if (view.hasSize &&
        !placed(
          box,
          view,
        ).overlaps((Offset.zero & view.size).inflate(margin))) {
      return away;
    }
    break;
  }
  PictureWatch.walks++;

  // What an ancestor does not paint (offstage, a list's row kept alive out of it) is not on the screen.
  RenderObject child = box;
  final around = <Rect>[];
  for (var parent = box.parent; parent != null; parent = parent.parent) {
    if (!parent.paintsChild(child)) return away;
    if (parent is RenderAbstractViewport && parent is RenderBox) {
      final view = parent as RenderBox;
      if (view.hasSize) around.add(placed(view));
    }
    child = parent;
  }
  final screen = View.maybeOf(context);
  if (screen != null) {
    around.add(Offset.zero & screen.physicalSize / screen.devicePixelRatio);
  }

  final rect = placed(box);
  var place = PicturePlace.shown;
  for (final bounds in around) {
    if (!rect.overlaps(bounds.inflate(margin))) return away;
    if (!rect.overlaps(bounds)) place = PicturePlace.near;
  }
  return place;
}
