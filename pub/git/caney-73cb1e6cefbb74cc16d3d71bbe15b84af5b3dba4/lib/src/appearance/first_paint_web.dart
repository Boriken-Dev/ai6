import 'package:material_ui/material_ui.dart' show ThemeMode;
import 'package:web/web.dart' as web;

/// Keeps [mode] and the id of [look] where `caney_mode.js` reads them at the next load, by the page's own path. The
/// system's mode is kept too: where nothing is kept, a page draws its own.
void keepForFirstPaint(ThemeMode mode, String look) {
  try {
    // The browser's own reading of the address, as the script's: Dart's would undo an escape.
    final path = web.URL(web.document.baseURI).pathname;
    web.window.localStorage
      ..setItem('caney.mode:$path', mode.name)
      ..setItem('caney.look:$path', look);
  } on Object {
    // A page that may keep nothing draws its own mode, else the system's.
  }
}
