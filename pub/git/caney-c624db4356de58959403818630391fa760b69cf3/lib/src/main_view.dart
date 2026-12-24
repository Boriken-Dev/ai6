import 'dart:ui' show PlatformDispatcher;

/// The view of the main window the app made in Dart (`WindowsHost.run(mainWindow:)`) while it is open; null for an app whose
/// runner made its main window.
int? dartMainView;

/// The first non-null result of [windowOf] across the engine's views, trying [dartMainView] before the rest in id order; null
/// when there is no engine yet.
T? mainViewWindow<T extends Object>(
  T? Function(int engine, int viewId) windowOf,
) {
  final engine = PlatformDispatcher.instance.engineId;
  if (engine == null) return null;
  final main = dartMainView;
  final ids = [
    for (final view in PlatformDispatcher.instance.views) view.viewId,
  ]..sort();
  for (final view in [
    ?main,
    for (final id in ids)
      if (id != main) id,
  ]) {
    final window = windowOf(engine, view);
    if (window != null) return window;
  }
  return null;
}
