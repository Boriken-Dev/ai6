import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

import '../files/listen_web.dart' show guardDocument;
import 'app_windows.dart';
import 'attention_web.dart';
import 'fullscreen_web.dart';
import 'seam.dart';
import 'web_fallback.dart';
import 'web_views.dart';
import 'window_fullscreen.dart';
import 'window_places.dart';

// What a browser does: windows that are views of the running app when the page started in multi-view mode and Flutter's windowing
// is on, else inline.

BrowserViewWindows? _factory;

/// The windows this page opens.
AppWindows createAppWindows([WindowPlaces? places]) {
  // Before a window's shims hold the page's own `focus` and `blur` back from later listeners.
  pageAttention;
  // From the start, so that the app's other tabs know of this one whatever it reads itself.
  appAttention;
  final factory = _factory ??= BrowserViewWindows.ofPage();
  final fallback = webFallbackFor(
    multiView: factory != null,
    pageReason: webViewsReason,
    windowing: windowingEnabled,
  );
  if (fallback == null) {
    installWebWindowingOwner(factory!);
    return FlutterWindows(places);
  }
  return InlineWindows(webFallback: fallback);
}

/// The full screen of the page or browser window [context] is drawn in.
WindowFullscreen? windowFullscreenOf(BuildContext context) =>
    documentFullscreenOf(context);

/// Runs [app], which already has its windows: in multi-view mode the page's own view is added by the bootstrap and drawn here.
void startApp(Widget app) {
  if (webMultiView) {
    // Before the bootstrap adds the page's view, whose engine subscribes to the ratio's changes once.
    WindowRatio.install();
    return runWidget(MainView(child: app));
  }
  runApp(app);
}

/// Answers every drag of files over the page's own document until the returned function is called: a file dropped where no area
/// takes it does not open in the browser and take the page away from the app.
VoidCallback guardDrops() => guardDocument(web.document);

/// A browser has no window of the managed kind: its windows are views the engine adds.
bool get nativeWindows => false;
