import 'package:flutter/widgets.dart';

import 'app_windows.dart';
import 'fallback.dart';
import 'platform_io.dart'
    if (dart.library.js_interop) 'platform_web.dart'
    as platform;
import 'seam.dart' show managedWindowsRoot;

/// A main window the app makes itself, as Outer Office does: Flutter's `WindowManager` draws it and the app's other windows
/// from one registry, and the stock runner makes no view of its own.
@immutable
class MainWindow {
  const MainWindow({required this.size, required this.title, this.onClosed});

  final Size size;
  final String title;

  /// Runs when the main window is closed; by default the app exits.
  final VoidCallback? onClosed;
}

/// Gives an app its [AppWindows] and draws the windows it opens.
abstract final class WindowsHost {
  /// [app] with [AppWindows] for the widgets below, and the place the windows are drawn, for an app on the stock runner: its
  /// one view is the main window. [windows] defaults to what the platform opens, which [webMode] shapes in a browser; the host
  /// disposes the windows it made, and a change of [webMode] closes them and opens the platform's again.
  static Widget wrap(
    Widget app, {
    AppWindows? windows,
    WebWindowMode webMode = WebWindowMode.auto,
  }) => _WindowsHost(windows: windows, webMode: webMode, child: app);

  /// Starts [app] with its windows: the engine's one view is the main window, or [mainWindow] is one the app makes.
  ///
  /// In a browser started in multi-view mode (`tool/web/flutter_bootstrap.js`) the page's own view is added by the bootstrap and
  /// drawn with `runWidget`, and every other window is another view of the running app; elsewhere the page is one view.
  static void run(
    Widget app, {
    WebWindowMode webMode = WebWindowMode.auto,
    MainWindow? mainWindow,
  }) {
    WidgetsFlutterBinding.ensureInitialized();
    if (mainWindow != null && platform.nativeWindows) {
      runWidget(
        managedWindowsRoot(
          size: mainWindow.size,
          title: mainWindow.title,
          onMainClosed: mainWindow.onClosed,
          builder: (context, windows) => app,
        ),
      );
      return;
    }
    platform.startApp(wrap(app, webMode: webMode));
  }
}

/// What a page that is a second copy of an app (the fallback, [WebWindowMode.copies]) does: it is told what to show by its
/// address and reaches the page that opened it over a [WindowLink].
abstract final class WindowCopy {
  /// What this page was started with when it is a second copy; null for the app itself.
  static WindowLaunch? get launch => platform.currentWindowLaunch();

  /// This page's end of the link to the page that opened it.
  static WindowLink connect(WindowLaunch launch) =>
      platform.connectWindowLink(launch);

  /// Gets the page ready: sets the title [launch] names.
  static void prepare(WindowLaunch launch) =>
      platform.prepareCopyWindow(launch);

  /// Closes this page, which only a window another page opened may do.
  static void closeSelf() => platform.closeCopyWindow();

  /// Whether this page's opener has closed, or was never there.
  static bool get openerGone => platform.copyOpenerGone;
}

final class _WindowsHost extends StatefulWidget {
  const _WindowsHost({
    required this.windows,
    required this.webMode,
    required this.child,
  });

  final AppWindows? windows;
  final WebWindowMode webMode;
  final Widget child;

  @override
  State<_WindowsHost> createState() => _WindowsHostState();
}

final class _WindowsHostState extends State<_WindowsHost> {
  late AppWindows _windows;
  late bool _owned;

  @override
  void initState() {
    super.initState();
    _make();
  }

  void _make() {
    _owned = widget.windows == null;
    _windows = widget.windows ?? platform.createAppWindows(widget.webMode);
  }

  @override
  void didUpdateWidget(_WindowsHost oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.windows != widget.windows ||
        (_owned && oldWidget.webMode != widget.webMode)) {
      final old = _windows;
      final owned = _owned;
      _make();
      if (owned) old.dispose();
    }
  }

  @override
  void dispose() {
    if (_owned) _windows.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) =>
      AppWindowsScope(windows: _windows, child: _windows.host(widget.child));
}
