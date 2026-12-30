import 'dart:ui' show Display, Rect;

import 'place_fit.dart';

/// Where the windows of a system are, on one that tells an app and lets it say. Its units are its own: physical pixels on Windows, GTK's
/// on X11, AppKit's points on macOS, each with the origin at the top left.
abstract interface class PlaceSystem {
  /// The whole window of the view [view], its title bar with it, and how many units a logical pixel is in it; null when it is not
  /// known yet.
  WorkArea? frameOf(int view);

  /// Puts that window at [frame].
  void place(int view, Rect frame);

  /// The work areas of its displays, now, the main display's first.
  List<WorkArea> get areas;

  /// The work area of [display]; null where it cannot be told which that is.
  WorkArea? areaOf(Display display);

  /// Whether the window of [view] has the keyboard.
  bool isActive(int view);

  /// Whether showing a window undoes that it was maximised before.
  bool get showsPlain;

  /// Whether the window is on the screen.
  bool shown(int view);
}
