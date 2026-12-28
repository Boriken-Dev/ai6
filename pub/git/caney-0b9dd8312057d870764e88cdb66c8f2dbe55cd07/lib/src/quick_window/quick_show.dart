import 'dart:math' as math;
import 'dart:ui';

import '../windows/place_fit.dart';
import '../windows/seam.dart' show QuickView;

/// What a system does with a quick window beyond Flutter's own controller.
abstract interface class QuickShow {
  /// Whether the person's session is locked, where that is known at once.
  bool get locked;

  /// Whether Flutter's engine counts a hidden window as an open one: beside it a stock runner's window is never the last, and closes unasked.
  bool get hiddenCounts;

  /// Makes a window just made a quick one, and keeps it from being shown as its first frame is drawn.
  void prepare(QuickView view);

  /// Shows it at [size] over the others, on the screen the person is at, and answers whether it has the keyboard, within 2 seconds.
  Future<bool> open(QuickView view, Size size, String? token);

  /// Gives one that is open another size: its top edge stays where it is.
  void resize(QuickView view, Size size);

  /// Takes it off the screen; [giveBack]: the program that was in front before has the keyboard again.
  Future<void> close(QuickView view, {required bool giveBack});
}

/// Where a test draws it.
final class NoQuickShow implements QuickShow {
  const NoQuickShow();

  @override
  bool get locked => false;

  @override
  bool get hiddenCounts => false;

  @override
  void prepare(QuickView view) {}

  @override
  Future<bool> open(QuickView view, Size size, String? token) async {
    view
      ..resize(size)
      ..activate();
    return true;
  }

  @override
  void resize(QuickView view, Size size) => view.resize(size);

  @override
  Future<void> close(QuickView view, {required bool giveBack}) async {}
}

/// Where a window of [size] logical pixels opens for a person whose pointer is at [pointer]: in the middle of that display, a fifth down, so that
/// it can grow; as far up as it has to be seen whole.
Rect quickFrame(Offset pointer, Size size, List<WorkArea> areas) {
  final (:area, :scale) = homeOf(pointer & const Size(1, 1), areas);
  final width = math.min(size.width * scale, area.width);
  final height = math.min(size.height * scale, area.height);
  return Rect.fromLTWH(
    area.left + (area.width - width) / 2,
    math.min(area.top + area.height / 5, area.bottom - height),
    width,
    height,
  );
}
