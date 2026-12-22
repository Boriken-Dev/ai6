// Starts the engine for a page built with caney, in multi-view mode when measured to work, so that a window the app opens in
// the browser is another view of the running app (caney's WindowsHost.run reads what this leaves on `window`).
(function () {
  // The shims a pop-up view needs were measured in Chromium (Chrome, Edge) and Gecko (Firefox). Chromium reports "Chromium"
  // through `navigator.userAgentData`; Gecko has no `userAgentData` and is recognised by `window.mozInnerScreenX` and
  // `-moz-orient`.
  const measuredEngines = ["Chromium", "Gecko"];
  const knownOptions = ["viewsReason", "config", "engines"];

  // The engine's own files come from the build: CanvasKit from `canvaskit/` and the fonts for glyphs the app's fonts lack from
  // `assets/fonts/fallback/`, both below `<base href>`, so a network reaching nothing but the page's server still paints.
  // `<meta name="caney-engine-source" content="cdn">` opts into Flutter's CDN defaults.
  function engineSettings() {
    const source = document.querySelector('meta[name="caney-engine-source"]')?.getAttribute("content");
    if (source === "cdn") return {};
    return {
      canvasKitBaseUrl: new URL("canvaskit/", document.baseURI).href,
      fontFallbackBaseUrl: new URL("assets/fonts/fallback/", document.baseURI).href,
    };
  }

  // Where the start has got to, for the splash (caney_splash.js): "script", "engine" and "app".
  function reached(stage) {
    window.dispatchEvent(new CustomEvent("caney-load", { detail: stage }));
  }

  // Why this page starts no views, or null when it does. `caneyViewsReason` leaves it for the app (caney's WebWindowFallback):
  // app reason, "frame", "engine" (not on the list, or no `window.open`), else "views".
  function viewsReason(options) {
    if (typeof options.viewsReason === "function") {
      const reason = options.viewsReason();
      if (reason !== null && reason !== undefined) return reason;
    }
    if (window.top !== window) return "frame";
    if (typeof window.open !== "function") return "engine";
    const asked = new URLSearchParams(location.search).get("caney_windows");
    if (asked === "views") return null;
    const engines = Array.isArray(options.engines) ? options.engines : measuredEngines;
    const brands = (navigator.userAgentData?.brands ?? []).map((each) => each.brand);
    if (typeof window.mozInnerScreenX === "number" && CSS?.supports?.("-moz-orient", "vertical")) {
      brands.push("Gecko");
    }
    return brands.some((each) => engines.includes(each)) ? null : "engine";
  }

  function caneyStart(options) {
    const opts = options ?? {};
    for (const key of Object.keys(opts)) {
      if (!knownOptions.includes(key)) {
        throw new Error(`Unknown caneyStart option: ${key}`);
      }
    }
    const settings = { ...engineSettings(), ...opts.config };

    _flutter.loader.load({
      config: settings,
      onEntrypointLoaded: async (initializer) => {
        reached("script");
        const reason = viewsReason(opts);
        const views = reason === null;
        window.caneyViewsReason = reason ?? "views";
        const engine = await initializer.initializeEngine({ ...settings, multiViewEnabled: views });
        reached("engine");
        // The app's main() runs inside runApp() and reads this; the engine's handle exists only once it returns.
        window.caneyMultiView = views;
        const app = await engine.runApp();
        reached("app");
        if (!views) return;
        // The page's own view fills the window; the app's windows are views added to the documents of the browser windows it opens.
        const host = document.createElement("div");
        host.style.cssText = "position:fixed;inset:0";
        document.body.append(host);
        window.caneyMainView = app.addView({ hostElement: host });
        window.caneyApp = app;
      },
    });
  }

  window.caneyStart = caneyStart;
})();
