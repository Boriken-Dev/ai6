import 'dart:async';

import 'package:flutter/widgets.dart';

import 'fallback.dart' show WindowLink;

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

/// What a window is asked to be and to draw.
@immutable
class WindowRequest {
  const WindowRequest({
    required this.kind,
    required this.title,
    required this.builder,
    this.size = const Size(960, 720),
    this.location,
    this.args = const {},
    this.placement = WindowPlacement.auto,
    this.onClosed,
  });

  /// Names what the window shows (`run`, `chat`); a second copy of the app is told it.
  final String kind;

  /// The window's title.
  final String title;

  /// Draws the window's content, in this isolate, from the objects the main window holds.
  final WidgetBuilder builder;

  /// The size of the window's drawable area.
  final Size size;

  /// Where a second copy of the app shows the same content, resolved against the page's own address. Used only
  /// by the fallback ([WebWindowMode.copies]); a request without one cannot fall back.
  final Uri? location;

  /// Text arguments a second copy of the app is told with [kind].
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

  /// This end of the link to the window, for a window that is a second copy of the app and only shows what it is
  /// sent; null for a window that draws the content itself.
  WindowLink? get link;

  void setTitle(String title);

  void setSize(Size size);

  /// Brings the window to the front and gives it the keyboard. A browser may ignore this.
  void activate();

  /// Closes the window; closing it twice does nothing. A window being closed never stops what it showed.
  void close();
}

/// How the browser shows another window of the app.
enum WebWindowMode {
  /// [views] where the browser can, else [copies].
  auto,

  /// A browser window that is another view of the one running app: the same isolate, state and connections.
  /// Needs the multi-view bootstrap and Flutter's windowing.
  views,

  /// The fallback: a second copy of the app at a URL, reached over a [WindowLink].
  copies,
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

  /// Whether a window draws a widget this isolate gives it. False for a second copy of the app, which only shows
  /// what it is linked to.
  bool get drawsWidgets;

  /// The windows open now, oldest first.
  List<AppWindowHandle> get windows;

  /// Why the last [open] returned null; null after one that opened a window.
  WindowRefusal? get lastRefusal;

  /// Opens a window for [request], or returns null when the content must be shown inline: [lastRefusal] says why.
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
  List<AppWindowHandle> get windows => List.unmodifiable(_windows);

  @override
  bool get drawsWidgets => false;

  @override
  WindowRefusal? get lastRefusal => _refusal;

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
    unawaited(
      window.closed.then((_) {
        if (_windows.remove(window) && !_disposed) notifyListeners();
      }),
    );
    return window;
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
  InlineWindows({this.reason = WindowRefusal.unavailable});

  /// What [AppWindows.lastRefusal] says.
  final WindowRefusal reason;

  @override
  bool get available => false;

  @override
  AppWindowHandle? open(WindowRequest request) => refuse(
    request.placement == WindowPlacement.inline ? WindowRefusal.inline : reason,
  );
}
