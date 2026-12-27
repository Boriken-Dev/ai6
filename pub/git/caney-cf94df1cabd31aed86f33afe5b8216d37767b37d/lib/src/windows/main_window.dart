import 'package:flutter/foundation.dart';

import 'app_life.dart';

/// What the person's closing of the main window does.
enum MainClosing {
  /// The app ends, or [MainWindow.onClosed] runs.
  quits,

  /// The window goes and the app lives on: only [quitApp] ends it, and the system itself (Cmd+Q, signing out). Where the person could not get
  /// the app back without it the window is minimised, so that they find it again.
  hides,
}

/// The main window of an app that makes it in Dart (`WindowsHost.run(mainWindow:)`): `AppWindows.of(context).main`.
abstract interface class MainWindowHandle {
  /// False while the window is nowhere, not among the running programs either. A minimised one is shown.
  ValueListenable<bool> get shown;

  /// Shows the window where it was, and as large.
  void show();

  /// Takes the window away; nothing in it ends. Where the person could not get the app back
  /// without it, it is minimised instead: everywhere, for now.
  void hide();

  void minimize();

  /// Shows the window, brings it to the front and gives it the keyboard; false when the system kept it behind, which it may while the
  /// person uses another program: tell them with a notice then. [token] is the activation token that came with a click; only
  /// Wayland has one.
  Future<bool> raise({String? token});
}

/// Ends the app, as Cmd+Q does and the closing of a main window that [MainClosing.quits]: each `CloseGuard` is asked, a hidden window with one
/// is raised for it, and each `AppLifecycleListener` after them; then [MainWindow.lastWork] is done, where the windows are is kept, the last work
/// of caney's own is done and the app exits.
///
/// False when one of them refused, or a question is open already; the app goes on then. A second call meanwhile gets the answer of the first.
/// On a page and on a phone it answers false and does nothing.
Future<bool> quitApp() => appLife.quit();
