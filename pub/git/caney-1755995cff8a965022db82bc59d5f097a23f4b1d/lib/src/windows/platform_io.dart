import 'dart:io' show Platform;

import 'package:flutter/widgets.dart';

import 'app_windows.dart';
import 'seam.dart';

// What a platform with `dart:io` does: windows of its own engine on the desktop, none elsewhere.

/// The windows this platform opens: native ones on Windows, Linux and macOS when Flutter's windowing is on, else none.
AppWindows createAppWindows() {
  return nativeWindows ? FlutterWindows() : InlineWindows();
}

/// Runs [app], which already has its windows.
void startApp(Widget app) => runApp(app);

/// A drop reaches an app through the platform, not through a document: nothing to guard.
VoidCallback guardDrops() => () {};

/// Whether this platform draws a main window the app makes itself.
bool get nativeWindows =>
    windowingEnabled &&
    (Platform.isWindows || Platform.isLinux || Platform.isMacOS);
