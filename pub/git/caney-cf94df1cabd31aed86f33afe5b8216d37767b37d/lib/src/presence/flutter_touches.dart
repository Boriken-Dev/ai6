import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';

import 'app_touches.dart';

/// The app's own keys and pointer. `browser_touches.dart` has a page's.
final AppTouches appTouches = FlutterTouches();

/// Those that reach Flutter, from every window of the app.
final class FlutterTouches extends AppTouches {
  @override
  void begin() {
    GestureBinding.instance.pointerRouter.addGlobalRoute(_pointer);
    HardwareKeyboard.instance.addHandler(_key);
  }

  @override
  void end() {
    GestureBinding.instance.pointerRouter.removeGlobalRoute(_pointer);
    HardwareKeyboard.instance.removeHandler(_key);
  }

  void _pointer(PointerEvent event) {
    switch (event) {
      // A window that opens or moves under a pointer that rests tells a motion too.
      case PointerHoverEvent() || PointerMoveEvent():
        if (event.delta != Offset.zero) touched();
      case PointerDownEvent() ||
          PointerUpEvent() ||
          PointerSignalEvent() ||
          PointerPanZoomStartEvent() ||
          PointerPanZoomUpdateEvent():
        touched();
    }
  }

  bool _key(KeyEvent event) {
    touched();
    return false;
  }
}
