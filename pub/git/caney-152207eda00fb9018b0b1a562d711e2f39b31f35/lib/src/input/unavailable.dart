import 'package:flutter/widgets.dart';

import 'pointer_lock.dart';
import 'system_keys.dart';

/// A system that keeps its keys.
final class NoKeys extends KeyHold {
  NoKeys() : super(SystemKeys.unavailable);

  @override
  void hold(int viewId) {}

  @override
  void letGo() {}
}

/// A system that locks no pointer.
final class NoPointer implements PointerHold {
  @override
  bool get available => false;

  @override
  void lock(
    int viewId,
    Rect area, {
    required ValueChanged<bool> onLocked,
    required ValueChanged<Offset> onMotion,
  }) => onLocked(false);

  @override
  void release() {}

  @override
  void pointerEvent() {}
}
