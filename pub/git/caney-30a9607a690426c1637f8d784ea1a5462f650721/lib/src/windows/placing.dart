// Where a window asked into a place goes, in a system's own units.
import 'dart:ui' show Offset, Size;

import 'package:flutter/widgets.dart' show WidgetsBinding;

import 'app_life.dart';
import 'app_windows.dart';
import 'place_fit.dart';
import 'place_system.dart';
import 'place_system_io.dart'
    if (dart.library.js_interop) 'place_system_web.dart'
    as platform;

/// Stands in for the system's windows in caney's own tests.
PlaceSystem? placeSystemForTesting;

PlaceSystem? _system;

/// The places of the system the app runs on; null where it takes and tells none, and in a browser.
PlaceSystem? placeSystem() =>
    placeSystemForTesting ?? (_system ??= platform.createPlaceSystem());

/// The corner a [WindowPlace] names, and the work area it is measured in.
typedef Spot = ({Offset corner, WorkArea home});

/// Where [place] is: on the display it names, else on [from]. Null where the system tells no display.
Spot? spotOf(PlaceSystem system, WindowPlace place, {WorkArea? from}) {
  final areas = system.areas;
  if (areas.isEmpty) return null;
  final display = place.display;
  final home =
      (display == null ? null : system.areaOf(display)) ?? from ?? areas.first;
  return (corner: home.area.topLeft + place.at * home.scale, home: home);
}

/// The work area the window of [view] is on; null while the system tells no frame of it, or one that is on none, as Windows does
/// of a minimised window.
WorkArea? areaOfView(PlaceSystem system, int view) {
  final areas = system.areas;
  final frame = system.frameOf(view);
  return frame == null || !areas.any((it) => it.area.overlaps(frame.area))
      ? null
      : homeOf(frame.area, areas);
}

/// The work area of the app's window in use: the one with the keyboard, else the main one.
WorkArea? openerArea(PlaceSystem system) {
  final views = [
    for (final view in WidgetsBinding.instance.platformDispatcher.views)
      view.viewId,
  ];
  final view =
      views.where(system.isActive).firstOrNull ??
      appLife.main?.view ??
      views.firstOrNull;
  return view == null ? null : areaOfView(system, view);
}

/// Puts the window of [view] with its corner at [spot], as large as it is in logical pixels and within a person's reach. [drawn] is
/// its drawable area, for one the system tells no frame of yet.
void moveWindow(PlaceSystem system, int view, Spot spot, Size drawn) {
  final areas = system.areas;
  if (areas.isEmpty) return;
  final frame = system.frameOf(view);
  final logical = frame == null ? drawn : frame.area.size / frame.scale;
  // In the units of the display it lands on, which the offset may have taken it off the one it was measured on.
  final landing = homeOf(spot.corner & logical * spot.home.scale, areas);
  final want = fitFrame(spot.corner & logical * landing.scale, areas);
  system.place(view, want);
  // The system resizes a window as it comes to a display of another scale.
  if (system.frameOf(view) case final now? when now.area != want) {
    system.place(view, want);
  }
}
