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

  /// Whether this seat is the one the picture is shown in.
  final shown = ValueNotifier(false);

  /// Told when the surface must build again for a reason [shown] does not say.
  final changed = ValueNotifier(0);

  /// False while the surface is out of the tree: what it built may then be taken in this same frame.
  bool inTree = true;

  /// False while the surface is out of the tree or its tickers are off.
  bool _active = true;

  /// Lets the notifiers go, with the surface.
  void dispose() {
    shown.dispose();
    changed.dispose();
  }

  @override
  String toString() => 'PictureSeat($id)';
}

/// What keeps a picture that is in one place at a time where the shown seat is.
abstract interface class PictureStage {
  /// What moving the picture to another window does now.
  ValueListenable<PictureMove> get move;

  /// [seat] is the one shown now; null when none is.
  void showIn(PictureSeat? seat);

  /// [seat] leaves the tree or stops counting, perhaps for a while (moved to another place).
  void park(PictureSeat seat);

  /// The surface of [seat] is gone for good.
  void leave(PictureSeat seat);

  /// Lets the picture go.
  void dispose();
}

/// The platform's half of an [ElementPicture]: it puts the element where the shown seat is. A parked seat's nodes must not keep the
/// element, and `dispose` gives it back as it was.
abstract interface class ElementStage implements PictureStage {
  /// What draws the element for [seat], built only while the seat is the one shown.
  Widget build(
    BuildContext context,
    PictureSeat seat, {
    required BoxFit fit,
    required bool takesPointer,
  });
}

/// Makes the stage of an element in tests in place of the platform's; null is the platform's own.
ElementStage Function(Object element, PictureResume? resume)? debugElementStage;

/// The seats of one element or widget and the rule that picks the one shown.
final class PictureSeats {
  PictureSeats(this.stage);

  final PictureStage stage;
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
