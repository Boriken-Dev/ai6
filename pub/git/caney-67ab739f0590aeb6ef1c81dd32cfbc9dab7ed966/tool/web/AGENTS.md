# The page a web build is served in

## The page

A page built with caney copies `caney_bootstrap.js`, `caney_mode.js`, `caney_splash.css` and `caney_splash.js` into the app's `web/` folder with
`dart run caney:web [--to web]` (`--check` checks them with LF line endings and writes nothing). `flutter_bootstrap.js` stays the
app's own (`{{flutter_js}}`, `{{flutter_build_config}}` and `caneyStart();`), and `index.html` keeps the splash block between its
`<!-- caney splash -->` comments, with `caney_mode.js` and then the stylesheet `<link>` in the head, `caney_splash.js` and `caney_bootstrap.js` before
`flutter_bootstrap.js` (`tool/web/index.html` is an example).

- **Splash.** The block is in the page's first bytes, so it shows before any script of the build arrives, and `caney_splash.js` removes it
  on `flutter-first-frame` (captured on the `window`, so multi-view mode as well). No inline script, no inline style, no `style=`.
  The mark is the app's: put an `<img>` or an inline `<svg>` in `.caney-splash-mark` (a 72 px slot; an `<svg>` takes `--caney-splash-mark`
  as its fill). Colours are the custom properties `--caney-splash-bg`, `-fg`, `-mark`, `-track`, `-bar`, light and dark by
  `prefers-color-scheme`; set them in the page's own stylesheet to take the app's. `prefers-reduced-motion` stops the animation. The text
  (`<p role="status" aria-live="polite">`) is a live region.
- **The chosen mode.** The outermost `AppearanceBuilder` (`package:caney/appearance.dart`) keeps the mode in force in the browser's storage under
  `caney.mode:<the page's path>`: `light`, `dark` or `system`. `caney_mode.js`, in the head, sets `data-caney-mode` on `<html>` from it before anything
  is drawn, and takes it off for `system`, so a dark app does not flash light. **The page's own default** is what its `index.html` writes,
  `<html data-caney-mode="dark">` (or `"light"`), none for the system's: it is drawn while nothing is kept, which is the very first visit and
  a browser that keeps nothing. An app whose `Appearance.defaultMode` is dark writes it, or that visit's splash is in the system's colours.
  Colours of the app's own are set for `:root[data-caney-mode="light"]` and `:root[data-caney-mode="dark"]` as well as by
  `prefers-color-scheme`. The engine's own first frame follows the app's theme. A page with no `caney_mode.js` is drawn as written.
  `tool/browser_test/chosen_mode.mjs` tries the script and the splash's ground.
- **The chosen look's ground.** Beside the mode the app keeps `caney.look:<the page's path>`, the look's id. A page that lists its looks, before
  `caney_mode.js`, as `<meta name="caney-looks" content='[["neutral","#FAFAFA","#121212"], ...]'>` (id, light ground, dark ground; the app's
  default first) is drawn in the kept look's ground, light or dark by the rules above: the script sets `--caney-look-light` and `-dark` on
  `<html>`, and the stylesheet draws `--caney-ground` over `--caney-splash-bg`, one of the page's own included. The other splash colours stay.
  What is kept is only compared with the listed ids: an id that is not listed, and nothing kept, give the first one's ground, and no colour comes
  from the storage. A malformed list leaves the page's splash colours in place. `pageWithLookGrounds` (`package:caney/testing.dart`) writes the line from the app's looks
  ([../../lib/src/appearance/AGENTS.md](../../lib/src/appearance/AGENTS.md), "The first paint on the web"). The colours are set through the
  CSSOM, which the content security policy below allows: `chosen_mode.mjs` serves its pages under it, in Chrome, Edge and Firefox.
- **Progress.** The hint steps through the stages the loader reports: the app's script has arrived (40%), the engine runs (70%), the app's
  `main()` has run (90%); until the first, the bar sweeps. It is not a fraction of bytes: the loader fetches the main script itself and does
  not report its progress, and a second request for the same file to measure it would download it twice. The bootstrap dispatches
  `caney-load` on the `window` with `detail` `script`, `engine`, `app` or `failed`; the splash's `data-text-script`, `data-text-engine` and
  `data-text-app` attributes are the words shown at each; where a stage has none, the text that is
  there stays, the page's own included if it set another language meanwhile.
- **Slow and failed.** On `failed` the splash sets `data-state="failed"` and shows the words of `data-text-failed` ("The app could not start.")
  in its live region, drops the bar and shows a button with the words of `data-text-reload` ("Reload") that loads the page again; the
  button takes the keyboard's focus only if nothing else of the page has it. When nothing has arrived for `data-slow-seconds` (20 by
  default, 0 for never; each stage the bootstrap reports starts the count again) it sets `data-state="slow"` and shows the words of
  `data-text-slow` ("The app is taking longer than usual to start.") and the same button; the bar stays, and both go, with the stage's
  words back, when the start goes on. Slow is not a failure and stops nothing. `caney_splash.js` makes the button
  (`.caney-splash-reload`); the words are the app's attributes; where it gives none, plain English, or Spanish on a page whose
  `lang` is Spanish, the first "Loading…" too. Measured with
  `tool/browser_test/start_failure.mjs` (16 cases) in Chrome 159, Edge 159 and Firefox 162.0.2: a missing CanvasKit file fails the start
  and the splash says so; a missing or held-back `main.dart.js` is only slow; another script's unhandled rejection or error shows
  nothing. Not measured: WebGL refused, `main()` throwing before the first frame.
- **Engine files.** The bootstrap gives the loader and `initializeEngine` `canvasKitBaseUrl` = `canvaskit/` and `fontFallbackBaseUrl` =
  `assets/fonts/fallback/`, each resolved against `document.baseURI`, so under `<base href="/app/">` they are `/app/canvaskit/` and
  `/app/assets/fonts/fallback/`. Flutter's own CDN defaults (Google's) are opt-in: `caneyStart({ engineFiles: "cdn" })`. `"build"`, or no option, is the build's
  files.
- **Fallback fonts.** `flutter build web` ships `canvaskit/` but no `assets/fonts/fallback/`. The engine asks there, in the paths of Google's
  font host without its `/s/` (`notosans/v36/<name>.ttf`, `roboto/v32/<name>.woff2`); it asks only for a script the app's own fonts lack
  (a glyph of Japanese text, an emoji). `dart tool/web/fallback_fonts.dart --from <folder> --to build/web [--flutter <root>] [--strict]`
  copies those files from a folder the app names, which holds them under those paths, to `<to>/assets/fonts/fallback/`; it downloads
  nothing and reads the list from the Flutter SDK it runs with (728 files for the pinned Flutter), so it is right for that Flutter.
  A file the folder lacks is listed, and `--strict` exits 1. Where a file is absent the engine gets a 404, logs a warning, and the
  glyphs it would have given show as the missing-glyph box; text the app's own fonts cover is not affected. Font files are not in
  this package.
- **`servedBase()`.** `package:caney/web.dart` (also in `caney.dart`): `Uri? servedBase()`. On the web the document's base address
  (`document.baseURI`, so a `<base href>` counts) as a folder: ending in `/`, no query, no fragment (a base naming a file gives its
  folder). Null off the web.
- **`viewDocument(context)`.** `package:caney/web.dart` (also in `caney.dart`): `Object? viewDocument(BuildContext context)` (a
  `web.Document` on the web, `Object?` in the shared signature so desktop builds do not import `package:web`). The `ownerDocument`
  of `ui_web.views.getHostElement(View.of(context).viewId)`; null off the web. Listen on the view's own document (for `paste`,
  `keydown` and the like), take it when the widget is mounted, and remove the listener when it goes. What a window's document gives is of that window's own
  classes, so `isA<web.Node>()` is false for it: cast plainly.
- **Content security policy.** `tool/web/content_security_policy.txt` is the policy of the test app, and the test app (`tool/browser_test/first_paint.mjs`)
  is served under `/some/prefix/` with it, with every request outside its origin blocked: it paints its first frame, the browser reports
  no violation and no request leaves the origin. In Chrome 159 and Edge 159:

  ```
  default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; style-src-elem 'self' 'unsafe-inline'; font-src 'self'; connect-src 'self'; img-src 'self' data: blob:; worker-src 'self' blob:; manifest-src 'self'; base-uri 'self'; form-action 'none'
  ```

  An app with a `PictureHost` over an element needs `media-src 'self' blob:` added to it: without it caney's own test of the
  browser (a silent `blob:` clip, `lib/src/playback/AGENTS.md`) cannot run and caney assumes that a moved element restarts.

  An app that shows another server's pictures (`lib/src/pictures/AGENTS.md`) names that server in `connect-src`, and in `img-src` too where it
  asks for the `<img>` fallback.

  `wasm-unsafe-eval` is for CanvasKit's WebAssembly; `'unsafe-inline'` for `<style>` elements only, since the engine writes its own
  `<style>` elements into the page (without it the browser refuses them and logs a violation, though the page still paints). Nothing of
  Google's is needed. With `engineFiles: "cdn"` the engine asks `https://www.gstatic.com` (CanvasKit) and `https://fonts.gstatic.com`
  (fallback fonts), so the policy must name them in the directives that load them (`script-src`, `connect-src`, `font-src`); only that the
  engine asks there is measured, not a full paint under such a policy. An app's own images, fonts and API belong in the matching
  directives. Measured in headless Chrome and Edge only.
