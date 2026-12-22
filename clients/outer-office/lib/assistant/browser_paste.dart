import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// Whether [event] is a paste to leave to the browser: Ctrl+V, or ⌘V on a Mac, in a web page.
///
/// The browser pastes into the focused field by itself and tells the page of the files with it. A
/// composer that took the key would read the clipboard through the API the browser asks leave for,
/// which gives text alone.
bool isBrowserPaste(KeyEvent event, {bool web = kIsWeb}) {
  if (!web || event is KeyUpEvent) return false;
  if (event.logicalKey != LogicalKeyboardKey.keyV) return false;
  final keys = HardwareKeyboard.instance;
  final mac =
      defaultTargetPlatform == TargetPlatform.macOS ||
      defaultTargetPlatform == TargetPlatform.iOS;
  return (mac ? keys.isMetaPressed : keys.isControlPressed) &&
      !keys.isAltPressed;
}
