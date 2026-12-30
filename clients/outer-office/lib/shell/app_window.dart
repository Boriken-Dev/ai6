/// A window of the app's own, such as Moneypenny's.
abstract interface class AppWindow {
  /// Closes the window; closing it twice does nothing.
  void close();

  /// Whether the window is gone.
  bool get isClosed;

  /// Brings the window to the front and gives it the keyboard.
  void activate();
}
