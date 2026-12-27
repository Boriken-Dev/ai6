import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

import 'picture.dart';

/// What the app does after a move that restarted its element; see `PictureHost`.
typedef PictureResume = Future<void> Function(PictureRestart restart);

/// One surface's claim on an element: the newest active one shows it.
final class PictureSeat {
  PictureSeat._(this.id);

  /// Increases with each seat made, so a larger id is a newer surface.
  final int id;

  /// Whether this seat is the one the element is shown in.
  final shown = ValueNotifier(false);

  /// False while the surface is out of the tree or its tickers are off.
  bool _active = true;

  @override
  String toString() => 'PictureSeat($id)';
}

/// The platform's half of an [ElementPicture]: it puts the element where the shown seat is.
abstract interface class ElementStage {
  /// What moving the element to another window does now.
  ValueListenable<PictureMove> get move;

  /// What draws the element for [seat], built only while the seat is the one shown.
  Widget build(
    BuildContext context,
    PictureSeat seat, {
    required BoxFit fit,
    required bool takesPointer,
  });

  /// [seat] is the one shown now; null when none is.
  void showIn(PictureSeat? seat);

  /// [seat] leaves the tree or stops counting, perhaps for a while (moved to another place): the element must not stay in its nodes.
  void park(PictureSeat seat);

  /// The surface of [seat] is gone for good.
  void leave(PictureSeat seat);

  /// Gives the element back as it was.
  void dispose();
}

/// Makes the stage of an element in tests in place of the platform's; null is the platform's own.
ElementStage Function(Object element, PictureResume? resume)? debugElementStage;

/// The seats of one element and the rule that picks the one shown.
final class PictureSeats {
  PictureSeats(this.stage);

  final ElementStage stage;
  final _seats = <PictureSeat>[];
  PictureSeat? _shown;
  bool _disposed = false;
  static int _next = 0;

  PictureSeat? get shown => _shown;

  /// A new surface's seat, the newest.
  PictureSeat take() {
    final seat = PictureSeat._(_next++);
    if (!_disposed) _seats.add(seat);
    _decide();
    return seat;
  }

  /// Whether [seat] counts: false while out of the tree or with its tickers off.
  void setActive(PictureSeat seat, bool active) {
    if (seat._active == active) return;
    seat._active = active;
    if (!active) stage.park(seat);
    _decide();
  }

  /// The surface of [seat] is gone.
  void leave(PictureSeat seat) {
    if (!_seats.remove(seat)) return;
    stage
      ..park(seat)
      ..leave(seat);
    _decide();
  }

  void _decide() {
    if (_disposed) return;
    final next = _seats.lastWhereOrNull((seat) => seat._active);
    if (next == _shown) return;
    _shown?.shown.value = false;
    _shown = next;
    stage.showIn(next);
    next?.shown.value = true;
  }

  void dispose() {
    if (_disposed) return;
    _disposed = true;
    _shown?.shown.value = false;
    _shown = null;
    _seats.clear();
    stage.dispose();
  }

  bool get disposed => _disposed;
}

extension<T> on List<T> {
  T? lastWhereOrNull(bool Function(T) test) {
    for (var i = length - 1; i >= 0; i--) {
      if (test(this[i])) return this[i];
    }
    return null;
  }
}
