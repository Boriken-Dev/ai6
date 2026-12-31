import 'package:flutter/widgets.dart';

/// Where a picture is: further than its margin or not shown, within the margin, or on the screen.
enum PicturePlace { away, near, shown }

/// One that is looked at after each frame.
abstract interface class PictureWatched {
  PicturePlace look();

  void saw(PicturePlace place);
}

/// One callback a frame for all the pictures that wait for something to move. It asks for no frame of its own.
final class PictureWatch {
  static final _watched = <PictureWatched>{};
  static var _scheduled = false;

  /// Frames looked at, and pictures followed all the way to the screen: what a test counts.
  static int frames = 0;
  static int walks = 0;

  static void add(PictureWatched one) {
    _watched.add(one);
    _schedule();
  }

  static void remove(PictureWatched one) => _watched.remove(one);

  static void _schedule() {
    if (_scheduled || _watched.isEmpty) return;
    _scheduled = true;
    WidgetsBinding.instance.addPostFrameCallback(_look);
  }

  static void _look(Duration _) {
    _scheduled = false;
    if (_watched.isEmpty) return;
    frames++;
    final seen = [for (final one in _watched) (one, one.look())];
    // Those on the screen first, so that theirs is asked for first.
    for (final place in PicturePlace.values.reversed) {
      for (final (one, at) in seen) {
        if (at == place && _watched.contains(one)) one.saw(at);
      }
    }
    _schedule();
  }
}
