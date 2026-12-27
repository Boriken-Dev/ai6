import 'dart:ui' show PlatformDispatcher;

import 'windows/app_life.dart';

/// The view of the main window the app made in Dart (`WindowsHost.run(mainWindow:)`) while it is open; null for an app whose
/// runner made its main window.
int? dartMainView;

/// Whether the main window is on its way out for good, or gone.
bool mainIsGoing = false;

/// How many requests to end the app are being answered: each may still be refused, and they overlap.
int mainEndsAsked = 0;

/// Whether nobody gets the main window back now. No other window stands in for it then.
bool get isMainLost => mainIsGoing || mainEndsAsked > 0 || appLife.isEnding;

/// [windowOf] the main window for a person who asks for the app; null when there is none any more, or none that is the app's own.
T? mainWindowToShow<T extends Object>(
  T? Function(int engine, int viewId) windowOf,
) => isMainLost ? null : mainViewWindow(windowOf);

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
