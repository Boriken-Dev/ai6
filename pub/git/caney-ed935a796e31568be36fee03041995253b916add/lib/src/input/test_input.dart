import 'package:flutter/widgets.dart';

import 'pointer_lock.dart';
import 'system_keys.dart';
import 'way_out.dart';

/// Stands in for the system's keys and the pointer's lock in a widget test, from when it is made until [dispose]; one at a time.
///
/// `flutter test` takes neither from the machine without it: both are unavailable there.
final class TestInput {
  TestInput({SystemKeys keys = SystemKeys.held, bool locks = true}) {
    if (_there) throw StateError('A TestInput is in place already.');
    _there = true;
    keyHold = _keys = _TestKeys(keys);
    pointerHold = _pointer = _TestPointer(locks);
  }

  static bool _there = false;

  final KeyHold _keysBefore = keyHold;
  final PointerHold _pointerBefore = pointerHold;
  late final _TestKeys _keys;
  late final _TestPointer _pointer;

  /// What the system says to a [SystemKeysArea] that asks for the keys. Set it for a window that goes full screen, say, or a system
  /// that takes the keys back; it holds at once.
  SystemKeys get keys => _keys.answer;
  set keys(SystemKeys answer) => _keys.change(answer);

  /// Whether the pointer is locked.
  bool get locked => _pointer.onLocked != null;

  /// Moves the locked pointer by [delta] logical pixels.
  void move(Offset delta) {
    final onMotion = _pointer.onMotion;
    if (onMotion == null) throw StateError('The pointer is not locked.');
    onMotion(delta);
  }

  /// What Ctrl+Alt+Shift+Escape does: the keys and the pointer are given back, at once.
  void wayOut() => WayOut.take();

  /// Ends the lock as the system does by itself, with Escape in a browser.
  void endLock() => _pointer.end();

  /// Puts back what was there; call it once the widgets that use it are gone.
  void dispose() {
    keyHold = _keysBefore;
    pointerHold = _pointerBefore;
    _keys.dispose();
    _there = false;
  }
}

final class _TestKeys extends KeyHold {
  _TestKeys(this.answer) : super(_unasked(answer));

  SystemKeys answer;
  bool _asked = false;

  static SystemKeys _unasked(SystemKeys answer) =>
      answer == SystemKeys.held ? SystemKeys.free : answer;

  void change(SystemKeys to) {
    answer = to;
    value = _asked ? to : _unasked(to);
  }

  @override
  void hold(int viewId) {
    _asked = true;
    value = answer;
  }

  @override
  void letGo() {
    _asked = false;
    value = _unasked(answer);
  }
}

final class _TestPointer implements PointerHold {
  _TestPointer(this.available);

  @override
  final bool available;
  ValueChanged<bool>? onLocked;
  ValueChanged<Offset>? onMotion;

  @override
  void lock(
    int viewId,
    Rect area, {
    required ValueChanged<bool> onLocked,
    required ValueChanged<Offset> onMotion,
  }) {
    this.onLocked = onLocked;
    this.onMotion = onMotion;
    onLocked(true);
  }

  void end() {
    final tell = onLocked;
    release();
    tell?.call(false);
  }

  @override
  void release() => onLocked = onMotion = null;

  @override
  void pointerEvent() {}
}
