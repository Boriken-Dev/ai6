import 'dart:async';
import 'dart:ui' as ui;

import 'package:flutter/services.dart';

import 'system_keys.dart';
import 'way_out.dart';

// Windows has one way for a program to have Alt+Tab or the Windows key: a low-level keyboard hook, which the system calls for each
// key of the session, on the thread that set it, before the key goes anywhere. The hook is set only while the keys are held. While
// it is, every key waits for this thread, and when the thread does not answer in time (LowLevelHooksTimeout, at most a second) the
// system goes on without it: a program that hangs keeps no key. So the hook stays on the window's thread, and does little.

const vkTab = 0x09, vkShift = 0x10, vkControl = 0x11, vkAlt = 0x12;
const vkEscape = 0x1B, vkSpace = 0x20, vkF4 = 0x73;
const vkLeftWindows = 0x5B, vkRightWindows = 0x5C;

/// What of Windows [Win32Keys] needs; a stand-in in caney's tests, which never set a hook.
abstract interface class KeyboardCalls {
  /// The top-level window of the view [viewId] when this thread is its own; 0 otherwise.
  int windowOf(int viewId);

  /// Sets the hook, whose keys go to [onKey]: true when it took the key. False when Windows refuses the hook.
  bool hook(bool Function(int key, {required bool down}) onKey);

  void unhook();

  /// The window the keyboard is in.
  int foreground();

  /// Whether [key] is down now, whichever window it went to.
  bool isDown(int key);

  /// Milliseconds since some moment.
  int now();
}

/// The system's keys on Windows.
final class Win32Keys extends KeyHold {
  Win32Keys(this.calls) : super(SystemKeys.free);

  final KeyboardCalls calls;
  int _window = 0;
  // The keys whose down was taken: their up is taken too, and no other up is, or Windows would think a key is still down.
  final _down = <int>{};
  int _heard = 0;

  static final _keys = <int, (PhysicalKeyboardKey, LogicalKeyboardKey)>{
    vkTab: (PhysicalKeyboardKey.tab, LogicalKeyboardKey.tab),
    vkEscape: (PhysicalKeyboardKey.escape, LogicalKeyboardKey.escape),
    vkSpace: (PhysicalKeyboardKey.space, LogicalKeyboardKey.space),
    vkF4: (PhysicalKeyboardKey.f4, LogicalKeyboardKey.f4),
    vkLeftWindows: (PhysicalKeyboardKey.metaLeft, LogicalKeyboardKey.metaLeft),
    vkRightWindows: (
      PhysicalKeyboardKey.metaRight,
      LogicalKeyboardKey.metaRight,
    ),
  };

  @override
  void hold(int viewId) {
    _window = calls.windowOf(viewId);
    if (_window == 0 || !calls.hook(_key)) return;
    _heard = calls.now();
    HardwareKeyboard.instance.addHandler(_check);
    value = SystemKeys.held;
  }

  @override
  void letGo() {
    if (value != SystemKeys.held) return;
    calls.unhook();
    HardwareKeyboard.instance.removeHandler(_check);
    for (final key in _down) {
      _give(key, ui.KeyEventType.up);
    }
    _down.clear();
    value = SystemKeys.free;
  }

  // In the hook: what is not decided here at once is left for later.
  bool _key(int key, {required bool down}) {
    _heard = calls.now();
    if (!down) {
      if (!_down.remove(key)) return false;
      _give(key, ui.KeyEventType.up);
      return true;
    }
    if (calls.foreground() != _window) return false;
    if (_down.contains(key)) {
      _give(key, ui.KeyEventType.repeat);
      return true;
    }
    final alt = calls.isDown(vkAlt);
    final control = calls.isDown(vkControl);
    if (key == vkEscape && alt && control && calls.isDown(vkShift)) {
      Future(WayOut.take);
      return true;
    }
    final taken = switch (key) {
      vkLeftWindows || vkRightWindows => true,
      vkTab || vkF4 || vkSpace => alt,
      vkEscape => alt || control,
      _ => false,
    };
    if (!taken) return false;
    _down.add(key);
    _give(key, ui.KeyEventType.down);
    return true;
  }

  // As the engine gives a key that came with no message of its own.
  void _give(int key, ui.KeyEventType type) {
    final (physical, logical) = _keys[key]!;
    final at = Duration(milliseconds: calls.now());
    Future(
      () => ui.PlatformDispatcher.instance.onKeyData?.call(
        ui.KeyData(
          timeStamp: at,
          type: type,
          physical: physical.usbHidUsage,
          logical: logical.keyId,
          character: null,
          synthesized: true,
        ),
      ),
    );
  }

  // Windows takes away the hook of a program that was late several times, and tells nobody: a key that came past the hook shows it.
  bool _check(KeyEvent event) {
    if (event.synthesized || calls.now() - _heard < 2000) return false;
    calls.unhook();
    _heard = calls.now();
    if (!calls.hook(_key)) WayOut.take();
    return false;
  }
}
