import 'dart:ui' show Rect;

import 'place_fit.dart';

/// Where the windows of a system are, on one that tells an app and lets it say. Its units are its own: physical pixels on Windows, GTK's
/// on X11.
abstract interface class PlaceSystem {
  /// The whole window of the view [view], its title bar with it, and how many units a logical pixel is in it; null when it is not
  /// known yet.
  WorkArea? frameOf(int view);

  /// Puts that window at [frame].
  void place(int view, Rect frame);

  /// Its displays, now.
  List<WorkArea> get areas;

  /// Whether showing a window undoes that it was maximised before.
  bool get showsPlain;

  /// Whether the window is on the screen.
  bool shown(int view);
}
