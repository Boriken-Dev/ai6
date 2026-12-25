import 'package:flutter/widgets.dart';

import 'app_windows.dart';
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
  /// one view is the main window. [windows] defaults to what the platform opens; the host disposes the windows it made.
  static Widget wrap(Widget app, {AppWindows? windows}) =>
      _WindowsHost(windows: windows, child: app);

  /// Starts [app] with its windows: the engine's one view is the main window, or [mainWindow] is one the app makes.
  ///
  /// In a browser started in multi-view mode (`tool/web/caney_bootstrap.js`) the page's own view is added by the bootstrap and
  /// drawn with `runWidget`, and every other window is another view of the running app; elsewhere the page is one view.
  static void run(Widget app, {MainWindow? mainWindow}) {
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
    platform.startApp(wrap(app));
  }
}

final class _WindowsHost extends StatefulWidget {
  const _WindowsHost({required this.windows, required this.child});

  final AppWindows? windows;
  final Widget child;

  @override
  State<_WindowsHost> createState() => _WindowsHostState();
}

final class _WindowsHostState extends State<_WindowsHost> {
  late AppWindows _windows;
  late bool _owned;
  late final VoidCallback _unguard;

  @override
  void initState() {
    super.initState();
    _make();
    _unguard = platform.guardDrops();
  }

  void _make() {
    _owned = widget.windows == null;
    _windows = widget.windows ?? platform.createAppWindows();
  }

  @override
  void didUpdateWidget(_WindowsHost oldWidget) {
    super.didUpdateWidget(oldWidget);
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
