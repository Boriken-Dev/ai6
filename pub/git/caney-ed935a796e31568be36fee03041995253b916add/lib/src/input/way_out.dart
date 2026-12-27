import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

/// Ctrl+Alt+Shift+Escape, which gives back the keys and the pointer whatever the app does.
///
/// The chord is heard where every key of the app is, before the focus tree and beside every other listener, so nothing in an app
/// keeps it from here. The focus tree does not get its Escape.
abstract final class WayOut {
  static final _listeners = <VoidCallback>{};
  static KeyEvent? _chord;

  static void addListener(VoidCallback listener) {
    if (_listeners.isEmpty) {
      HardwareKeyboard.instance.addHandler(_key);
      FocusManager.instance.addEarlyKeyEventHandler(_early);
    }
    _listeners.add(listener);
  }

  static void removeListener(VoidCallback listener) {
    if (!_listeners.remove(listener) || _listeners.isNotEmpty) return;
    HardwareKeyboard.instance.removeHandler(_key);
    FocusManager.instance.removeEarlyKeyEventHandler(_early);
  }

  /// The chord was pressed, or the system took back what was held: everything is let go of.
  static void take() {
    for (final listener in [..._listeners]) {
      listener();
    }
  }

  static bool _key(KeyEvent event) {
    final keys = HardwareKeyboard.instance;
    if (event is! KeyDownEvent ||
        event.logicalKey != LogicalKeyboardKey.escape ||
        !keys.isControlPressed ||
        !keys.isAltPressed ||
        !keys.isShiftPressed) {
      return false;
    }
    _chord = event;
    // Later: the focus tree is still to be kept from it, by a handler that goes with the last listener.
    Future(take);
    return true;
  }

  static KeyEventResult _early(KeyEvent event) => identical(event, _chord)
      ? KeyEventResult.handled
      : KeyEventResult.ignored;
}
