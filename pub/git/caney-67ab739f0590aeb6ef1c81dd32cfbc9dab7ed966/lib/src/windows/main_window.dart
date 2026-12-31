import 'package:flutter/foundation.dart';

import 'app_life.dart';

/// What the person's closing of the main window does.
enum MainClosing {
  /// The app ends, or [MainWindow.onClosed] runs.
  quits,

  /// The window goes and the app lives on, with its tray icon: only [quitApp] ends it, and the system itself (Cmd+Q, signing out). Where there
  /// is no tray icon the window is minimised, so that the person finds it again.
  hides,
}

/// The main window of an app that makes it in Dart (`WindowsHost.run(mainWindow:)`): `AppWindows.of(context).main`.
abstract interface class MainWindowHandle {
  /// False while the window is nowhere, not among the running programs either. A minimised one is shown.
  ValueListenable<bool> get shown;

  /// The title now, or its last one once the window is closed. [MainWindow.title] is its first.
  String get title;

  /// Names the window anew, where the system shows a window's name and to a screen reader: for what is in it.
  /// Nothing happens once it is closed.
  void setTitle(String title);

  /// Shows the window where it was, and as large.
  void show();

  /// Takes the window away; nothing in it ends. Without a tray icon of the app's the window is
  /// minimised instead.
  void hide();

  /// Minimises the window, and no more, whatever [minimizeHides] says.
  void minimize();

  /// What the person's closing of the window does, from the next closing on; [MainWindow.closing] is its first value. Not
  /// [MainClosing.hides] where [MainWindow.onClosed] is given (an assertion).
  MainClosing get closing;
  set closing(MainClosing value);

  /// Whether a minimise by the person takes the window away as [hide] does; [MainWindow.minimizeHides] is its first value. Set
  /// off, a window that such a minimise put away is not hidden again. Nothing tells of one on Wayland.
  bool get minimizeHides;
  set minimizeHides(bool value);

  /// Shows the window, brings it to the front and gives it the keyboard; false when the system kept it behind, which it may while the
  /// person uses another program: tell them with a notice then. [token] is the activation token that came with a click; only
  /// Wayland has one.
  Future<bool> raise({String? token});
}

/// Ends the app, as Cmd+Q does and the closing of a main window that [MainClosing.quits]: each `CloseGuard` is asked, a hidden window with one
/// is raised for it, and each `AppLifecycleListener` after them; then [MainWindow.lastWork] is done, where the windows are is kept, the last work
/// of caney's own is done, the tray icon goes and the app exits.
///
/// False when one of them refused, or a question is open already; the app goes on then. A second call meanwhile gets the answer of the first.
/// On a page and on a phone it answers false and does nothing.
Future<bool> quitApp() => appLife.quit();
