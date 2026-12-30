import 'dart:async';

import 'dart:ui' show Display;

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

import 'attention_io.dart'
    if (dart.library.js_interop) 'attention_web.dart'
    as attention;
import 'main_window.dart';

/// Where a window opens.
enum WindowPlacement {
  /// The best the platform has: a native window on the desktop, a browser window as a view of the running
  /// app on the web, and no window ([AppWindows.open] returns null) elsewhere.
  auto,

  /// A window of its own. On the web a pop-up browser window.
  window,

  /// A browser tab on the web; a window anywhere else.
  tab,

  /// No window: [AppWindows.open] returns null and the caller shows the content in its own page.
  inline,
}

/// Why [AppWindows.open] returned null.
enum WindowRefusal {
  /// The request asked for [WindowPlacement.inline].
  inline,

  /// This platform or build has no window to open: a phone, Flutter without windowing, a browser that did not
  /// start the app in multi-view mode.
  unavailable,

  /// The browser blocked the pop-up: it was not opened by a click or the person blocked pop-ups for the site.
  blocked,
}

/// Where a window stands: a point in the work area of a display, the part a taskbar or a menu bar leaves. It is where the window's top left
/// corner goes, its title bar with it.
///
/// A window that could not be taken hold of there is moved whole into the work area of the nearest display, as one kept by
/// [WindowPlaces] is. Wayland takes no place from a program, and a browser may put a window elsewhere: see [AppWindowHandle.setPlace].
@immutable
final class WindowPlace {
  const WindowPlace(this.at, {this.display});

  /// From the top left corner of the work area, in the display's logical pixels.
  final Offset at;

  /// The display. Null for a new window is the one of the app's window in use, the one it is opened from; for a window that is there, the
  /// one it is on. One that is gone since counts as null (X11 may take another of the same size and scale for it). A browser has
  /// the one only, that of the window: it is left out there.
  final Display? display;

  @override
  bool operator ==(Object other) =>
      other is WindowPlace &&
      other.at == at &&
      other.display?.id == display?.id;

  @override
  int get hashCode => Object.hash(at, display?.id);

  @override
  String toString() =>
      'WindowPlace($at${display == null ? '' : ', display: ${display!.id}'})';
}

/// What a window is asked to be and to draw.
@immutable
class WindowRequest {
  const WindowRequest({
    required this.kind,
    required this.title,
    required this.builder,
    this.size = const Size(960, 720),
    this.place,
    this.args = const {},
    this.placement = WindowPlacement.auto,
    this.onClosed,
  });

  /// Names what the window shows (`run`, `chat`).
  final String kind;

  /// The window's title.
  final String title;

  /// Draws the window's content, in this isolate, from the objects the main window holds.
  final WidgetBuilder builder;

  /// The size of the window's drawable area.
  final Size size;

  /// Where the window opens: it wins over where one of its [kind] was last (`WindowPlaces`), and with neither the system puts it where it
  /// likes. A tab has no place, and where a system takes none (Wayland) this changes nothing.
  final WindowPlace? place;

  /// Text arguments passed with [kind]. `WindowPlaces(rememberOpen: true)` writes them to its store as they are: they are no
  /// place for a password, a token or another secret.
  final Map<String, String> args;

  /// Where the window opens.
  final WindowPlacement placement;

  /// Runs once when the window is gone, whether the person closed it or [AppWindowHandle.close] did.
  final VoidCallback? onClosed;
}

/// A window [AppWindows.open] opened.
abstract interface class AppWindowHandle {
  /// Names this window among the ones its [AppWindows] holds.
  String get id;

  /// What the window was opened with.
  WindowRequest get request;

  /// Where the window actually opened: [WindowPlacement.window] or [WindowPlacement.tab].
  WindowPlacement get placement;

  /// The title now.
  String get title;

  /// The size of the window's drawable area now; [Size.zero] once it is gone.
  Size get size;

  /// Whether the window is gone.
  bool get isClosed;

  /// Completes when the window is gone, however it went.
  Future<void> get closed;

  void setTitle(String title);

  /// On a desktop, asked in a frame, it is done right after that frame, as [activate] is.
  void setSize(Size size);

  /// Moves the window to [place], in the size it has; a maximised one is restored first. On a desktop, asked in a frame, or while the window
  /// is being made, it is done right after, as [setSize] is.
  ///
  /// The answer is whether the system has a way, not whether the window has arrived: false on Wayland, for a browser tab, for a window that
  /// is closed, minimised or full screen, and in a test with no stand-in for the system. A window manager or a browser may still put it
  /// elsewhere.
  bool setPlace(WindowPlace place);

  /// Brings the window to the front and gives it the keyboard. A browser may ignore this.
  void activate();

  /// Closes the window; closing it twice does nothing. A window being closed never stops what it showed.
  void close();
}

/// Why a browser page's windows are not views of the running app: [AppWindows.webFallback].
enum WebWindowFallback {
  /// The browser's engine is not one measured to work with views (the bootstrap's list), or it has no `window.open`.
  engine,

  /// The page is in a frame.
  frame,

  /// The engine was not started in multi-view mode by the bootstrap: the page has no bootstrap of caney's, or an older one.
  start,

  /// Flutter's windowing is not on in this build.
  windowing,

  /// The app itself chose not to start views on this page.
  app,
}

/// Opens windows and keeps the list of the ones open.
///
/// `AppWindows.of(context)` is the one the app's [WindowsHost] gave. [open] is synchronous on purpose: a browser
/// opens a pop-up only inside the click that asked for it, so nothing may be awaited before it.
abstract interface class AppWindows implements Listenable {
  /// The windows of the nearest [WindowsHost] above [context].
  static AppWindows of(BuildContext context) {
    final windows = maybeOf(context);
    assert(() {
      if (windows == null) {
        throw FlutterError.fromParts([
          ErrorSummary('No AppWindows found in context.'),
          ErrorHint(
            'Wrap the app in WindowsHost.wrap or start it with WindowsHost.run.',
          ),
        ]);
      }
      return true;
    }());
    return windows!;
  }

  /// Like [of], null when there is none.
  static AppWindows? maybeOf(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<AppWindowsScope>()?.windows;

  /// Whether this platform can open a window of its own.
  bool get available;

  /// The windows open now, oldest first, without the main one.
  List<AppWindowHandle> get windows;

  /// The main window, where the app makes it in Dart (`WindowsHost.run(mainWindow:)`); null for the one of a stock runner, on a page and on a
  /// phone.
  MainWindowHandle? get main;

  /// Why the last [open] returned null; null after one that opened a window.
  WindowRefusal? get lastRefusal;

  /// Why a browser page's windows are not views of the running app; null where they are views, and off the web.
  WebWindowFallback? get webFallback;

  /// Whether any window of the app, the main one included, has the keyboard focus, so that the person is at the app: false when they
  /// are in another program or, in a browser, at another page: the app's other tabs count, where the page is secure. For deciding whether to raise a notification or keep a sign-in alive.
  ValueListenable<bool> get attended;

  /// Opens a window for [request], or returns null when the content must be shown inline: [lastRefusal] says why.
  /// On a desktop one asked for in a frame or a first build is made right after it, and any may be closed already as it is returned.
  AppWindowHandle? open(WindowRequest request);

  /// [app] with the place this platform draws its windows.
  Widget host(Widget app);

  /// Closes every window and lets go.
  void dispose();
}

/// Gives [windows] to the widgets below.
class AppWindowsScope extends InheritedWidget {
  const AppWindowsScope({
    required this.windows,
    required super.child,
    super.key,
  });

  final AppWindows windows;

  @override
  bool updateShouldNotify(AppWindowsScope oldWidget) =>
      windows != oldWidget.windows;
}

/// An [AppWindows] that keeps the list and tells when it changes, for an implementation to build on.
abstract class AppWindowList extends ChangeNotifier implements AppWindows {
  final _windows = <AppWindowHandle>[];
  WindowRefusal? _refusal;
  bool _disposed = false;

  @override
  WebWindowFallback? webFallback;

  @override
  List<AppWindowHandle> get windows => List.unmodifiable(_windows);

  @override
  MainWindowHandle? get main => null;

  @override
  WindowRefusal? get lastRefusal => _refusal;

  @override
  ValueListenable<bool> get attended => attention.appAttention;

  @override
  Widget host(Widget app) => app;

  /// Records that [open] gave nothing, and why; returns null for the caller to return.
  Null refuse(WindowRefusal reason) {
    _refusal = reason;
    return null;
  }

  /// Lists [window] until it is gone.
  T track<T extends AppWindowHandle>(T window) {
    _refusal = null;
    _windows.add(window);
    notifyListeners();
    unawaited(window.closed.then((_) => untrack(window)));
    return window;
  }

  /// Takes [window] out of the list at once, for one that is closing before its `closed` completes; twice does nothing.
  void untrack(AppWindowHandle window) {
    if (_windows.remove(window) && !_disposed) notifyListeners();
  }

  @override
  void dispose() {
    _disposed = true;
    for (final window in [..._windows]) {
      window.close();
    }
    super.dispose();
  }
}

/// Where a window cannot open: every [AppWindows.open] returns null and the caller shows the content inline.
final class InlineWindows extends AppWindowList {
  InlineWindows({
    this.reason = WindowRefusal.unavailable,
    WebWindowFallback? webFallback,
  }) {
    this.webFallback = webFallback;
  }

  /// What [AppWindows.lastRefusal] says.
  final WindowRefusal reason;

  @override
  bool get available => false;

  @override
  AppWindowHandle? open(WindowRequest request) => refuse(
    request.placement == WindowPlacement.inline ? WindowRefusal.inline : reason,
  );
}
