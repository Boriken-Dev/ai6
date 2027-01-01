{{flutter_js}}
{{flutter_build_config}}

// Starts the engine with caney_bootstrap.js (loaded before this file in index.html).
// Options (all optional):
//   viewsReason: () => string | null   // asked before caney's checks; return e.g. "app" to keep this page single-view, or null
//   config: { ... }                    // overrides engine settings (canvasKitBaseUrl, fontFallbackBaseUrl, ...)
//   engines: ["Chromium", "Gecko"]     // browser engines to start multi-view in
//   engineFiles: "build" | "cdn"       // where the engine's own files come from: this build (the default) or Flutter's CDNs
//   monospace: true                    // the family `monospace`, from the face `dart run caney:fonts` puts into web/
caneyStart();
