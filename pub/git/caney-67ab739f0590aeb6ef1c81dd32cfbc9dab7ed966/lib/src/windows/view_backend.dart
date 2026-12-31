import 'dart:ui' show Offset, Size;

import 'package:flutter/widgets.dart' show VoidCallback;

// What the web windowing owner needs from the browser, so that the one file that reaches Flutter's windowing API
// (seam.dart) names no browser type and the browser's file names no windowing type.

/// A browser window the factory opened, with one Flutter view added to its document.
abstract interface class ViewWindowBackend {
  /// The id of the engine's view in the window's document.
  int get viewId;

  /// The size of the window's drawable area now.
  Size get contentSize;

  /// Whether the window holds the keyboard focus.
  bool get isActivated;

  bool get isFullscreen;

  void setTitle(String title);

  /// Asks the browser for a window of [size]; it may refuse.
  void setSize(Size size);

  /// Asks the browser to move the window so that its top left corner is [at] from that of the available part of its screen, in CSS
  /// pixels; false where there is no way (a tab). The browser may put it elsewhere.
  bool setPlace(Offset at);

  /// Brings the window to the front; a browser may ignore this.
  void activate();

  /// Asks the browser to show the window full screen; it needs a gesture and may refuse.
  void setFullscreen(bool fullscreen);

  /// Closes the browser window and, in the frame after the view's widget left the tree, removes its view.
  void close();
}

/// What [ViewWindowFactory.open] is told.
final class ViewWindowSpec {
  const ViewWindowSpec({
    required this.size,
    required this.title,
    required this.tab,
    required this.onCloseRequested,
    required this.onClosed,
    required this.onChanged,
    this.at,
  });

  final Size size;
  final String title;

  /// Where to open it: from the top left corner of the available part of the screen of the window that asks, in CSS pixels. Null: where
  /// the browser likes, and for a tab.
  final Offset? at;

  /// A browser tab, not a pop-up window.
  final bool tab;

  /// The person closed the window, or the page left it: the owner asks its delegate what to do.
  final VoidCallback onCloseRequested;

  /// The window is gone without the owner having asked, such as when the opener closed.
  final VoidCallback onClosed;

  /// The window's size or focus changed.
  final VoidCallback onChanged;
}

/// Opens browser windows with a view of the running app in each.
abstract interface class ViewWindowFactory {
  /// Opens a window inside the gesture that asked for it, or returns null when the browser blocked it.
  ViewWindowBackend? open(ViewWindowSpec spec);
}

/// The browser refused to open a window: pop-ups are blocked for the page, or nothing in the click asked for it.
final class WindowBlockedException implements Exception {
  const WindowBlockedException();

  @override
  String toString() =>
      'WindowBlockedException: the browser blocked the window; allow pop-ups for this page';
}
