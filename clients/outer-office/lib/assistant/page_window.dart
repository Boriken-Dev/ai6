import 'page_window_stub.dart'
    if (dart.library.js_interop) 'page_window_web.dart'
    as platform;

/// The browser document of the window the person last pressed a key or a button in, which a link
/// opens through: a browser lets a window open only through the window that was clicked, and the
/// app's windows are views of one page. Null off the web, and until there is an input.
abstract final class ActiveWindow {
  static Object? document;

  /// Records [document] as the window in use; null (off the web) changes nothing.
  static void note(Object? document) {
    if (document != null) ActiveWindow.document = document;
  }
}

/// Opens [url] in a new tab through the window of [document]: true when the browser allowed it,
/// false when it was refused, and null when that window is gone or there is no browser.
typedef WindowOpen = bool? Function(Object document, Uri url);

/// The platform's [WindowOpen]; a test replaces it with a fake window.
WindowOpen windowOpen = platform.openInWindow;
