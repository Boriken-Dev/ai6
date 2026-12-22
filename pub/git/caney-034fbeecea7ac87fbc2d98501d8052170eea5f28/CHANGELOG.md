# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- `WebWindowFallback.app`: returned when the app's `viewsReason` option refuses views on the page (such as `"app"`).
- `viewDocument(BuildContext)` in `package:caney/web.dart`: returns the `ownerDocument` of the view's host element on the web, or null
  off the web.
- `bin/web.dart` (`dart run caney:web [--to web] [--check]`): copies or checks `caney_bootstrap.js`, `caney_splash.css` and
  `caney_splash.js` with LF line endings without touching `flutter_bootstrap.js` or `index.html`.
- Multi-view browser windows in Firefox (Gecko):
  - `Shims` in `lib/src/windows/web_views.dart` retries `NotAllowedError` `navigator.clipboard.readText` and `writeText` calls from the
    focused activated pop-up (`_clipboardFromPopups`), because Firefox requires transient user activation in the calling document.
  - `tool/web/flutter_bootstrap.js` includes `"Gecko"` in `measuredEngines`, detected via `window.mozInnerScreenX` and
    `CSS.supports("-moz-orient", "vertical")`.
  - `tool/browser_test/bidi.mjs` drives `popup_view.mjs` (34 of 34 measurable cases pass, 3 IME composition cases unmeasurable over BiDi),
    `views_reason.mjs` (6 of 6) and `first_paint.mjs` (6 of 6) against Firefox 162.0.2 over WebDriver BiDi (`CANEY_DRIVER=bidi`);
    `window.caneyShimsOff` disables individual shims for measurement.
- A browser window draws at the pixel ratio of its own screen. The engine keeps one ratio for the page, so the page now takes that of
  the window in use (the opener or the pop-up last focused, pressed or opened) and follows a change of it while the window is open
  (`WindowRatio`, installed by `WindowsHost.run`). The other window is drawn at that ratio until it is used. Measured with an emulated
  scale in Chrome and Edge. A page's own `matchMedia('(resolution: <n>dppx)')` query hears the change too, as a real one does (`change`
  on each flip of `matches`, `onchange`, `addListener`); the engine's and a page's queries are held only while they have a listener.
- The browser tests also run on a Wasm build (`flutter build web --release --wasm`) in Chrome; their servers send `.mjs` as JavaScript.
- `AppWindows.webFallback`, a `WebWindowFallback?` (`engine`, `frame`, `start`, `windowing`): why a browser page's windows are
  not views, null where they are. `InlineWindows(webFallback:)` and `AppWindowList.webFallback` carry it for windows an app makes.
- `tool/web/flutter_bootstrap.js` leaves `window.caneyViewsReason` and starts views by a list of engines measured to work
  (`["Chromium"]` by `navigator.userAgentData.brands`), which a page may replace with `window.caneyViewEngines`;
  `tool/browser_test/views_reason.mjs` checks each reason in a browser.
- A web bootstrap that paints at once: `tool/web/caney_splash.css`, `caney_splash.js` and the example `tool/web/index.html` give a loading
  splash (the app's mark in a slot, light and dark colours as custom properties, reduced motion, a live region, no inline script or
  style) that steps through the loader's stages and goes at `flutter-first-frame`.
- `tool/web/flutter_bootstrap.js` takes CanvasKit from the build's `canvaskit/` and the fallback fonts from `assets/fonts/fallback/`, under
  the page's `<base href>`; Google's CDNs are opt-in with `<meta name="caney-engine-source" content="cdn">`.
- `tool/web/fallback_fonts.dart` puts the fallback fonts the engine asks for into a build from a folder the app names; it downloads nothing.
- `servedBase()` in `package:caney/web.dart`: the document's base address as a folder, null off the web.
- `tool/web/content_security_policy.txt`, the policy a page built with caney needs, and `tool/browser_test/first_paint.mjs`, which paints the
  test app under a path prefix with it and every outside request blocked.
- `SignInNotice` and `SignInNoticeAction`: a notice above the sign-in button can offer an action (a text button the app handles), on `SignInScreen.notice` and on `SignInRefused.action`; `SignInScreen.notice` is now a `SignInNotice?`.
- `SignInScreen`, one sign-in screen for the web and the desktop, over data and callbacks: the methods offered in order (password,
  one-time code, recovery code, passkey, certificate) as centred tabs or, on a narrow screen or past four, a picker; one callback per
  method answering `SignedIn`, `SignInRefused`, `SignInWait` or `SignInNextStep`; the account named and the methods replaced on a next
  step; autofill hints in one `AutofillGroup` and `TextInput.finishAutofillContext` on success; brand, strings, light and dark.
- `SignInBackground`, a background design as data (picture from an asset or an address, fit, alignment, tint, scrim, gradient, panel
  opacity) drawn under a panel whose opacity `panelOpacityFor` raises until text keeps 4.5:1 contrast over any picture; the picture
  fades in unless the person asked for reduced motion.
- `SignInBackground.svgAsset` and `SignInBackground.svgString`: a vector background that scales to any window, drawn in sentinel colours
  (`#a00001`, ...) that `colours` replaces with the theme's `ColorScheme` colours, so one drawing serves light and dark. It is
  recoloured once per theme change, takes the same panel, scrim, tint, gradient and reduced-motion rules as a picture, and falls
  back to the gradient when it cannot be read. `recolourSvg` is the replacement on its own.
- `PasskeyAuthenticator`: passkeys through `navigator.credentials.get` on the web (`package:web`), through webauthn.dll on Windows (`dart:ffi`, on its own isolate) and through AuthenticationServices on macOS (a plugin under `macos/`); not available on Linux. `PasskeyRequest.origin` names the origin Windows signs in `clientDataJSON`, and a desktop request must name `rpId`.
- Sign-in slots: `SignInBrand.wordmark` (a widget drawn in place of the visible name, which stays its accessible label) and
  `SignInStrings.heading` (the panel's heading, a semantics header); `SignInScreen.accountHints` for the account field's autofill
  hints; a show-password button on the password field (`showPassword`, `hidePassword`); `SignInScreen.notice`, a message shown above
  the button at the start; `SignInCallbacks.startAgain`, a "start again" action on a next step (`SignInStrings.startAgain`); and
  `SignInBackground.label`, a picture credit at the lower start corner on a 4.5:1 panel, left out when the window leaves no room
  (`signInLabelMaxWidth`, `signInLabelMaxHeight`).
- The submit button is off while a field the current method needs is empty and follows typing and autofill. A refusal, a wait, a failure
  and "Signed in." are one notice above the button, in a live region.
- Depends on `material_ui` and `flutter_svg`.
- `AppWindows.open(WindowRequest)` returns an `AppWindowHandle`, or null when the content must be shown inline (`lastRefusal`:
  `inline`, `unavailable` or `blocked`). `WindowPlacement` is `auto`, `window`, `tab` or `inline`.
- `WindowsHost.wrap` draws the app's windows beside an app on the stock runner; `WindowsHost.run` starts an app, with a main window
  the app makes (`MainWindow`) or the engine's one view, and in a browser started in multi-view mode draws the page's own view with
  `runWidget`.
- Native windows on Windows, Linux and macOS over Flutter's multi-window API. A window is unregistered before it is destroyed and
  its controller is disposed in the frame after its widget left the tree.
- Browser windows that are views of the running app: `WebWindowingOwner`, installed as `WidgetsBinding.windowingOwner`, opens a
  `window.open` pop-up (or a tab) inside the click and adds a view to it with `app.addView`; `removeView` runs when the pop-up
  closes, and the opener's `pagehide` closes every pop-up. A blocked pop-up opens nothing.
- Page-side shims that give a pop-up's view what the engine reads from the opener's window and document: keys re-dispatched on the
  opener, `selectionchange` forwarded, widened `instanceof` for the checked constructors, the opener's `activeElement` following
  the window focused last, and frames and visibility from a visible pop-up while the opener is hidden.
- `tool/web/flutter_bootstrap.js` starts the engine in multi-view mode; `tool/browser_test` drives a real browser through typing,
  composition, Enter, arrows, Tab, a shortcut, a paste, focus switching, frames with the opener minimised, three ways a window
  ends, and a blocked pop-up; it passes in Chromium 156 on Linux and in Chrome 159 and Edge 159 on Windows.
- `docs/upstream` holds the engine change and its pull request text.

### Changed

- `tool/web/caney_bootstrap.js` holds the shared web start (`caneyStart(options)`), leaving `tool/web/flutter_bootstrap.js` as the
  app's template. An app that copied the old `flutter_bootstrap.js` now:
  run `dart run caney:web` (`--check` to verify) to copy `caney_bootstrap.js`, `caney_splash.css` and `caney_splash.js` into `web/`,
  load `caney_bootstrap.js` before `flutter_bootstrap.js` in `index.html` and drop `window.caneyViewEngines`,
  and replace `flutter_bootstrap.js` with `{{flutter_js}}`, `{{flutter_build_config}}` and `caneyStart({ viewsReason, config, engines })`.
- The bootstrap no longer starts views in any browser that has `navigator.userAgentData`: it starts them in an engine on its list.

### Removed

- `window.caneyViewEngines`: pass `engines` to `caneyStart` instead.
- The second-copy window fallback: `WebWindowMode`, the `webMode` argument on `WindowsHost.run` and `WindowsHost.wrap`,
  `WindowRequest.location`, `AppWindowHandle.link`, `AppWindows.drawsWidgets`, `WebWindowFallback.asked`, `WindowLaunch`,
  `WindowLink`, `StringWindowLink`, `MemoryWindowLink`, `newWindowLinkId`, `WindowBackend`, `BackendWindows`, `BackendWindow`,
  `CopyWindows`, `BroadcastWindowLink`, `WindowCopy`, `fallback.dart`, `web_copies.dart`, and the `?caney_windows=copies` and
  `caney_window` address parameters (addresses carrying them are treated as ordinary addresses). Pass nothing in place of `webMode`;
  when a browser cannot open views, `AppWindows.open` returns null (`lastRefusal`: `unavailable`) and the app shows the content
  inline.

### Fixed

- A paste key in a browser window that is a view of the app inserted the text twice when the app reads the clipboard for that key
  itself: the page cancelled the pop-up's key only when the copy re-dispatched on the opener was already cancelled, and the engine
  cancels it a microtask later, so the browser's native paste ran as well. The copy's cancellation is now forwarded to the pop-up's
  key whenever it comes, as the engine does for a key in the opener's own view: a key the framework handled is the framework's, and
  a key it did not handle (a text field's native paste) keeps the browser's behaviour. `tool/browser_test` has a field that pastes
  for itself, in a window and in the opener, and finds the page with a relative `CANEY_PAGE`.
