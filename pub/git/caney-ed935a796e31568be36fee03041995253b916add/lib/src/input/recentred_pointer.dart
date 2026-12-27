import 'dart:async';

import 'package:flutter/widgets.dart';

import 'pointer_lock.dart';

/// The calls of a system whose pointer a program may read and put somewhere.
abstract interface class PointerCalls {
  bool get available;

  /// Whether the window of the view [viewId] is the one in use.
  bool inFront(int viewId);

  /// Where the pointer is, in the system's units; null when it does not say.
  (int, int)? position();

  /// Puts the pointer at [x], [y].
  void place(int x, int y);

  /// The system's place of [point] of the view [viewId], and how many of its units make a logical pixel; null without a window.
  ({int x, int y, double scale})? placeOf(int viewId, Offset point);
}

/// A lock made of putting the pointer back in the middle of the area after each motion.
///
/// Nothing is confined or grabbed, so a program that hangs leaves the person a pointer that moves as ever.
final class RecentredPointer implements PointerHold {
  RecentredPointer(this.calls);

  final PointerCalls calls;
  int? _view;
  Timer? _again;
  late ({int x, int y, double scale}) _middle;
  late (int, int) _start;
  late ValueChanged<bool> _onLocked;
  late ValueChanged<Offset> _onMotion;

  // What a hand moves between two calls.
  static const _near = 16;

  @override
  bool get available => calls.available;

  @override
  void lock(
    int viewId,
    Rect area, {
    required ValueChanged<bool> onLocked,
    required ValueChanged<Offset> onMotion,
  }) {
    final start = calls.position();
    final middle = calls.inFront(viewId)
        ? calls.placeOf(viewId, area.center)
        : null;
    if (start == null || middle == null) return onLocked(false);
    calls.place(middle.x, middle.y);
    // A system may take the call and leave the pointer where it was: one motion would then be told again and again.
    final now = calls.position();
    if (now == null ||
        (now.$1 - middle.x).abs() > _near ||
        (now.$2 - middle.y).abs() > _near) {
      calls.place(start.$1, start.$2);
      return onLocked(false);
    }
    _view = viewId;
    _start = start;
    _middle = middle;
    _onLocked = onLocked;
    _onMotion = onMotion;
    // Xwayland follows a program that puts the pointer somewhere only while the pointer is hidden, which it is by then.
    _again = Timer(const Duration(milliseconds: 100), () {
      pointerEvent();
      if (_view != null) calls.place(middle.x, middle.y);
    });
    onLocked(true);
  }

  @override
  void pointerEvent() {
    final view = _view;
    if (view == null) return;
    if (!calls.inFront(view)) {
      _again?.cancel();
      _view = null;
      return _onLocked(false);
    }
    final now = calls.position();
    if (now == null) return;
    final (x, y) = (now.$1 - _middle.x, now.$2 - _middle.y);
    if (x == 0 && y == 0) return;
    calls.place(_middle.x, _middle.y);
    _onMotion(Offset(x / _middle.scale, y / _middle.scale));
  }

  @override
  void release() {
    final view = _view;
    if (view == null) return;
    _again?.cancel();
    _view = null;
    // Where the person left it, unless another window has it now.
    if (calls.inFront(view)) calls.place(_start.$1, _start.$2);
  }
}
