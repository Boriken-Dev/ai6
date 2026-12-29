/// What a system does with the main window beyond Flutter's own controller. A window is named by its view's id.
abstract interface class MainShow {
  /// Keeps a window just made from being shown as its first frame is drawn.
  void holdBack(int view);

  /// Shows a window that is hidden, held back or minimised; [minimized]: among the running programs, with no window on the screen.
  void show(int view, {required bool minimized});

  void hide(int view);

  /// Minimises a window that is shown, or that its first frame would show; false where Flutter's own call does it as well.
  bool minimize(int view);

  /// Shows the window in front with the keyboard, and answers whether the system did it, within 2 seconds.
  Future<bool> raise(int view, String? token);

  /// Calls [wanted] when the person asks the system itself for the app: a press on its icon in the Dock of macOS.
  void listen(void Function() wanted);

  /// Whether a window that the system says is minimised, and that caney did not minimise, was minimised by the person. False
  /// where the window's messages tell of that instead (`hearCloses`), and where it cannot be told: a window that a window
  /// manager only puts behind another says that it is minimised too.
  bool isMinimizedByPerson(int view);

  /// Whether [hide] of a minimised window brings it back from there first, and the system tells of that as of any other.
  bool get unminimizesToHide;

  void dispose();
}

/// Where there is no main window of the app's to move: a page, a phone, `flutter test`.
final class NoMainShow implements MainShow {
  const NoMainShow();

  @override
  void holdBack(int view) {}

  @override
  void show(int view, {required bool minimized}) {}

  @override
  void hide(int view) {}

  @override
  bool minimize(int view) => false;

  @override
  Future<bool> raise(int view, String? token) async => false;

  @override
  void listen(void Function() wanted) {}

  @override
  bool isMinimizedByPerson(int view) => false;

  @override
  bool get unminimizesToHide => false;

  @override
  void dispose() {}
}

/// Asks [done] every 20 milliseconds, for [most].
Future<bool> soon(
  bool Function() done, {
  Duration most = const Duration(milliseconds: 500),
}) async {
  final since = Stopwatch()..start();
  while (!done()) {
    if (since.elapsed >= most) return false;
    await Future<void>.delayed(const Duration(milliseconds: 20));
  }
  return true;
}
