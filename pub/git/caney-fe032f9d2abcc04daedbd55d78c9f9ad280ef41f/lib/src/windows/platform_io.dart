import 'dart:io' show Platform;

import 'package:flutter/widgets.dart';

import 'app_windows.dart';
import 'fallback.dart';
import 'seam.dart';

// What a platform with `dart:io` does: windows of its own engine on the desktop, none elsewhere.

/// The windows this platform opens: native ones on Windows, Linux and macOS when Flutter's windowing is on, else none.
AppWindows createAppWindows(WebWindowMode mode) {
  return nativeWindows ? FlutterWindows() : InlineWindows();
}

/// Runs [app], which already has its windows.
void startApp(Widget app) => runApp(app);

/// A desktop's windows are windows of its own engine: no page is a second copy.
WindowLaunch? currentWindowLaunch() => null;

WindowLink connectWindowLink(WindowLaunch launch) =>
    throw UnsupportedError('A desktop window draws its content itself');

void prepareCopyWindow(WindowLaunch launch) {}

void closeCopyWindow() {}

bool get copyOpenerGone => true;

/// Whether this platform draws a main window the app makes itself.
bool get nativeWindows =>
    windowingEnabled &&
    (Platform.isWindows || Platform.isLinux || Platform.isMacOS);
