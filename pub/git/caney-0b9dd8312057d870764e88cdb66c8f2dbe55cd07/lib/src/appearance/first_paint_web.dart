import 'package:material_ui/material_ui.dart' show ThemeMode;
import 'package:web/web.dart' as web;

/// Keeps [mode] where `caney_mode.js` reads it at the next load, by the page's own path. The system's is kept too:
/// where nothing is kept, a page draws its own mode.
void keepModeForFirstPaint(ThemeMode mode) {
  try {
    // The browser's own reading of the address, as the script's: Dart's would undo an escape.
    final key = 'caney.mode:${web.URL(web.document.baseURI).pathname}';
    web.window.localStorage.setItem(key, mode.name);
  } on Object {
    // A page that may keep nothing draws its own mode, else the system's.
  }
}
