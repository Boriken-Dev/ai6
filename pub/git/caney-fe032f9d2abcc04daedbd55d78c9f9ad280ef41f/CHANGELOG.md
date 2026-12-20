# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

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
- `PasskeyAuthenticator`: passkeys through `navigator.credentials.get` on the web (`package:web`); on the desktop it is not available.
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
- The fallback: `WindowLaunch` (an address query or text), `WindowLink` (`MemoryWindowLink`, and a `BroadcastChannel` link in the
  browser), `WindowBackend` with `BackendWindows` for windows a host owns, and `CopyWindows`, a second copy of the app at a URL.
  `WebWindowMode` chooses between them.
- `tool/web/flutter_bootstrap.js` starts the engine in multi-view mode; `tool/browser_test` drives a real browser through typing,
  composition, Enter, arrows, Tab, a shortcut, a paste, focus switching, frames with the opener minimised, three ways a window
  ends, and a blocked pop-up; it passes in Chromium 156 on Linux and in Chrome 159 and Edge 159 on Windows.
- `docs/upstream` holds the engine change and its pull request text.

### Fixed

- A paste key in a browser window that is a view of the app inserted the text twice when the app reads the clipboard for that key
  itself: the page cancelled the pop-up's key only when the copy re-dispatched on the opener was already cancelled, and the engine
  cancels it a microtask later, so the browser's native paste ran as well. The copy's cancellation is now forwarded to the pop-up's
  key whenever it comes, as the engine does for a key in the opener's own view: a key the framework handled is the framework's, and
  a key it did not handle (a text field's native paste) keeps the browser's behaviour. `tool/browser_test` has a field that pastes
  for itself, in a window and in the opener, and finds the page with a relative `CANEY_PAGE`.
