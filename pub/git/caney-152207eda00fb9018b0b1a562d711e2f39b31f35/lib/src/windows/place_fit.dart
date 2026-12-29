import 'dart:math' as math;
import 'dart:ui' show Offset, Rect, Size;

/// The part of a display that windows may fill, in the system's own units, and how many of them a logical pixel is there.
typedef WorkArea = ({Rect area, double scale});

// In logical pixels: the strip at the top of a window that a person drags it by, and how much of it must be in sight.
const _strip = 32.0, _grip = 96.0, _gripHeight = 16.0;

// A maximised or snapped window's frame is a little larger than the area it fills.
const _slack = 16.0;

/// The one of [areas] most of [frame] is in, else the nearest to it. There is at least one.
WorkArea homeOf(Rect frame, List<WorkArea> areas) {
  double seen(WorkArea it) {
    final part = it.area.intersect(frame);
    return part.width <= 0 || part.height <= 0 ? 0 : part.width * part.height;
  }

  double away(WorkArea it) {
    final centre = frame.center, area = it.area;
    return (centre -
            Offset(
              centre.dx.clamp(area.left, area.right),
              centre.dy.clamp(area.top, area.bottom),
            ))
        .distance;
  }

  return areas.reduce((best, next) {
    final more = seen(next) - seen(best);
    if (more != 0) return more > 0 ? next : best;
    return away(next) < away(best) ? next : best;
  });
}

/// Where a window last at [frame] opens now: there while a person can still take hold of its top on one of [areas], else moved into the
/// nearest one, and made smaller where it is larger than that. A window larger than all of them together is made smaller too.
Rect fitFrame(Rect frame, List<WorkArea> areas) {
  if (areas.isEmpty) return frame;
  final all = areas.map((it) => it.area).reduce((a, b) => a.expandToInclude(b));
  final home = homeOf(frame, areas);
  final slack = _slack * home.scale;
  final held = areas.any((it) {
    final strip = Rect.fromLTWH(
      frame.left,
      frame.top,
      frame.width,
      _strip * it.scale,
    ).intersect(it.area);
    return strip.width >= math.min(_grip * it.scale, frame.width) &&
        strip.height >= _gripHeight * it.scale;
  });
  if (held &&
      frame.width <= all.width + slack &&
      frame.height <= all.height + slack) {
    return frame;
  }
  final area = home.area;
  final size = Size(
    math.min(frame.width, area.width),
    math.min(frame.height, area.height),
  );
  return Offset(
        frame.left.clamp(area.left, area.right - size.width),
        frame.top.clamp(area.top, area.bottom - size.height),
      ) &
      size;
}
