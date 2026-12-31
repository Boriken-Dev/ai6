import 'dart:io' show Platform;

import 'package:flutter/widgets.dart';

import '../files/linux_gtk.dart' show LinuxGtkCalls;
import 'app_windows.dart';
import 'seam.dart';
import 'window_fullscreen.dart';
import 'window_places.dart';

// What a platform with `dart:io` does: windows of its own engine on the desktop, none elsewhere.

/// The windows a stock runner's app opens: native ones on Windows and Linux when Flutter's windowing is on, else none.
/// Under `flutter test`, which has no runner, the test's own on macOS too.
AppWindows createAppWindows([WindowPlaces? places]) {
  return nativeWindows &&
          (opensBesideStockView(Platform.operatingSystem) ||
              Platform.environment.containsKey('FLUTTER_TEST'))
      ? FlutterWindows(places)
      : InlineWindows();
}

/// Whether a window opens beside the one view a stock runner made. Not on macOS: its engine takes a second view only when the
/// runner made none before Dart ran (Flutter's engine-only runner, with `WindowsHost.run` and a `MainWindow`), and throws there.
bool opensBesideStockView(String operatingSystem) =>
    operatingSystem == 'windows' || operatingSystem == 'linux';

/// The full screen of the window [context] is drawn in.
WindowFullscreen? windowFullscreenOf(BuildContext context) =>
    nativeFullscreenOf(context);

/// Runs [app], which already has its windows.
void startApp(Widget app) => runApp(app);

/// A drop reaches an app through the platform, not through a document: nothing to guard. On Linux what an earlier isolate of the
/// process left in GTK (a hot restart) is let go first, so GTK calls none of its code.
VoidCallback guardDrops() {
  if (Platform.isLinux) LinuxGtkCalls.releaseEarlier();
  return () {};
}

/// Whether this platform draws a main window the app makes itself.
bool get nativeWindows =>
    windowingEnabled &&
    (Platform.isWindows || Platform.isLinux || Platform.isMacOS);
