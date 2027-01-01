import 'package:flutter/widgets.dart';

import '../shell/open_menus.dart' show watchMenuBack;
import 'app_windows.dart';
import 'main_end_io.dart' if (dart.library.js_interop) 'main_end_web.dart';
import 'main_window.dart';
import 'platform_io.dart'
    if (dart.library.js_interop) 'platform_web.dart'
    as platform;
import 'seam.dart' show managedWindowsRoot;
import 'window_places.dart';

/// A main window the app makes itself: Flutter's `WindowManager` draws it and the app's other windows
/// from one registry, and the stock runner makes no view of its own.
@immutable
class MainWindow {
  const MainWindow({
    required this.size,
    required this.title,
    this.onClosed,
    this.startShown = true,
    this.closing = MainClosing.quits,
    this.minimizeHides = false,
    this.lastWork,
  }) : assert(
         closing == MainClosing.quits || onClosed == null,
         'a window that hides is not closed',
       );

  final Size size;
  final String title;

  /// Runs when the main window is closed; by default the app exits.
  final VoidCallback? onClosed;

  /// False for a start that shows no window, not for a moment: as the person signs in, say. The app is in the tray
  /// then (`AppTray`); where it has no icon there within 10 seconds the window is minimised. [MainWindowHandle.show] and [MainWindowHandle.raise] show it.
  final bool startShown;

  /// What the person's closing of the window does, until [MainWindowHandle.closing] is set.
  final MainClosing closing;

  /// Whether a minimise by the person (the title bar's button, the window's menu; what else counts is by system) takes the window away as
  /// [MainWindowHandle.hide] does, until [MainWindowHandle.minimizeHides] is set. Nothing tells of one on Wayland.
  final bool minimizeHides;

  /// What the app does last, once, however it is quit: [quitApp], Cmd+Q, the Dock's Quit, the closing of a main window that ends it, a request
  /// of the app's own (`exitApplication(AppExitType.cancelable)`). Each `CloseGuard` is asked before it. The windows stay as they are meanwhile
  /// and take no input. It may take as long as it needs; a Quit after 5 seconds of it ends the app without the rest, and an error is reported
  /// and ends it as well. It begins as the person signs out too, and may be cut off there. `exit` and `AppExitType.required` do not run it.
  final Future<void> Function()? lastWork;
}

/// Gives an app its [AppWindows] and draws the windows it opens.
abstract final class WindowsHost {
  /// [app] with [AppWindows] for the widgets below, and the place the windows are drawn, for an app on the stock runner: its
  /// one view is the main window. [windows] defaults to what the platform opens; the host disposes the windows it made.
  ///
  /// [places] remembers the windows it opens; the main window is the runner's own business. It is for the platform's windows, not for
  /// [windows] of the app's. A host has those it was made with while it is mounted: others need a new key.
  static Widget wrap(Widget app, {AppWindows? windows, WindowPlaces? places}) {
    assert(
      windows == null || places == null,
      'places is for the platform\'s windows',
    );
    return _WindowsHost(windows: windows, places: places, child: app);
  }

  /// Starts [app] with its windows: the engine's one view is the main window, or [mainWindow] is one the app makes.
  ///
  /// In a browser started in multi-view mode (`tool/web/caney_bootstrap.js`) the page's own view is added by the bootstrap and
  /// drawn with `runWidget`, and every other window is another view of the running app; elsewhere the page is one view.
  ///
  /// [places] remembers the size and place of [mainWindow] and of the windows opened.
  ///
  /// An open menu of caney takes the system's Back before [app] hears of it: its `PopScope`s are not told.
  static void run(Widget app, {MainWindow? mainWindow, WindowPlaces? places}) {
    WidgetsFlutterBinding.ensureInitialized();
    // Before the app starts, so that its navigator is asked after.
    watchMenuBack();
    if (mainWindow != null && platform.nativeWindows) {
      guardMainEnd();
      runWidget(
        managedWindowsRoot(
          size: mainWindow.size,
          title: mainWindow.title,
          onMainClosed: mainWindow.onClosed,
          startShown: mainWindow.startShown,
          closing: mainWindow.closing,
          minimizeHides: mainWindow.minimizeHides,
          lastWork: mainWindow.lastWork,
          places: places,
          builder: (context, windows) => app,
        ),
      );
      return;
    }
    platform.startApp(wrap(app, places: places));
  }
}

final class _WindowsHost extends StatefulWidget {
  const _WindowsHost({
    required this.windows,
    required this.places,
    required this.child,
  });

  final AppWindows? windows;
  final WindowPlaces? places;
  final Widget child;

  @override
  State<_WindowsHost> createState() => _WindowsHostState();
}

final class _WindowsHostState extends State<_WindowsHost> {
  late AppWindows _windows;
  late bool _owned;
  late final VoidCallback _unguard;
  late final WindowPlaces? _places;

  @override
  void initState() {
    super.initState();
    _places = widget.places;
    _make();
    _unguard = platform.guardDrops();
    guardMainEnd();
  }

  void _make() {
    _owned = widget.windows == null;
    _windows = widget.windows ?? platform.createAppWindows(_places);
  }

  @override
  void didUpdateWidget(_WindowsHost oldWidget) {
    super.didUpdateWidget(oldWidget);
    // Reported, not thrown: thrown from here, the host's elements would be left behind.
    assert(() {
      if (identical(widget.places, _places)) return true;
      FlutterError.reportError(
        FlutterErrorDetails(
          exception: AssertionError(
            'A WindowsHost keeps the places it was made with: give it a new key, or change what changes on the places '
            'themselves.',
          ),
          library: 'caney',
        ),
      );
      return true;
    }());
    if (oldWidget.windows != widget.windows) {
      final old = _windows;
      final owned = _owned;
      _make();
      if (owned) old.dispose();
    }
  }

  @override
  void dispose() {
    _unguard();
    if (_owned) _windows.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) =>
      AppWindowsScope(windows: _windows, child: _windows.host(widget.child));
}
