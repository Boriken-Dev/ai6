import 'dart:ui' show Display;

import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:flutter/widgets.dart' show BuildContext;

import 'platform_io.dart'
    if (dart.library.js_interop) 'platform_web.dart'
    as platform;

/// Whether the window a widget is drawn in is full screen: [value] is what the window says of itself, not what was asked, and
/// listeners hear it change, by [request] or by the person's own keys.
///
/// ```dart
/// final fullscreen = WindowFullscreen.of(context);
/// if (fullscreen != null) {
///   ValueListenableBuilder(
///     valueListenable: fullscreen,
///     builder: (context, on, _) => IconButton(
///       icon: Icon(on ? Icons.fullscreen_exit : Icons.fullscreen),
///       onPressed: () => fullscreen.request(!on),
///     ),
///   );
/// }
/// ```
abstract interface class WindowFullscreen implements ValueListenable<bool> {
  /// The one of the window [context] is drawn in, or null where that window cannot be asked: a phone, and the window the stock
  /// runner makes on a desktop (`WindowsHost.run` with a `mainWindow` makes one that can).
  ///
  /// One window has one, whoever asks. Ask again after a widget moved to another window.
  static WindowFullscreen? of(BuildContext context) =>
      platform.windowFullscreenOf(context);

  /// Asks for full screen, or to leave it. The system may refuse: then [value] stays, and no error is thrown.
  ///
  /// [display] is the screen to fill, by default the one the window is on. Only Windows honours it. In a browser the call has to
  /// come from a click or a key, with nothing awaited before it. On a desktop, asked in a frame, it is done right after that frame.
  void request(bool on, {Display? display});
}
