import 'app_windows.dart';

/// Why a browser page's windows are not views of the running app, from what the bootstrap left for the page ([multiView],
/// [pageReason]) and what the build has ([windowing]); null where they are views.
WebWindowFallback? webFallbackFor({
  required bool multiView,
  required String? pageReason,
  required bool windowing,
}) {
  if (!multiView) {
    return switch (pageReason) {
      'engine' => WebWindowFallback.engine,
      'frame' => WebWindowFallback.frame,
      'app' => WebWindowFallback.app,
      _ => WebWindowFallback.start,
    };
  }
  return windowing ? null : WebWindowFallback.windowing;
}
