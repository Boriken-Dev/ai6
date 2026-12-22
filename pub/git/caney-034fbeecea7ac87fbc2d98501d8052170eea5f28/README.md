# caney

[![Version](https://img.shields.io/badge/version-0.0.0--alpha.0-blue.svg)](https://github.com/Boriken-Dev/caney/blob/main/CHANGELOG.md#unreleased)
[![Flutter](https://img.shields.io/badge/flutter-main%203.51.0--1.0.pre--291-blue.svg)](https://github.com/Boriken-Dev/caney/blob/main/tool/flutter.lock)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/Boriken-Dev/caney/blob/main/LICENSE)
[![Docs](https://img.shields.io/badge/docs-latest-blue.svg)](https://boriken-dev.github.io/caney/)
[![CI](https://img.shields.io/github/actions/workflow/status/Boriken-Dev/caney/test.yml)](https://github.com/Boriken-Dev/caney/actions/workflows/test.yml)

caney is the shared Flutter app framework of Boriken Dev. **One call opens a window of your app: a native window on the desktop, and
on the web a browser window that is another view of the same running app, with the same state and connections.** Where a browser cannot
do that, `open` returns null and the caller shows the content inline.

## Features

- **Windows on the desktop** — `AppWindows.open` over Flutter's multi-window API on Windows, Linux and macOS, with the main window
  either the stock runner's view or one the app makes.
- **Windows on the web** — `window.open` and `app.addView`, so typing, IME composition, Enter, Tab, shortcuts and focus work in the
  new window as they do in the page, in Chrome, Edge, Chromium and Firefox (typing with an input method is not tested in Firefox); a blocked pop-up opens nothing and the caller shows the content inline.
- **One sign-in screen**: `SignInScreen` takes the methods offered (password, one-time code, recovery code, passkey, certificate), a callback
  for each that answers in, refused, wait or next step, a brand and a background design, and works for the web and the desktop: centred
  tabs or a picker, password-manager autofill, passkeys through the platform (`navigator.credentials.get` in a browser, Windows Hello through webauthn.dll, macOS through AuthenticationServices), light and dark, and a
  background picture (or an SVG drawn in the theme's colours) under a panel that keeps 4.5:1 text contrast; a wordmark slot, a button that
  follows what is typed, a show-password toggle, inline refusal notices announced to screen readers, a start-again action and a picture credit.
- **A page that paints at once** — a loading splash (the app's mark, light and dark, reduced motion, a live region) that goes at the first
  frame; CanvasKit and the fallback-font address taken from the build, not Google's CDNs; `servedBase()` for where the app is served; and the
  content security policy such a page needs. See `AGENTS.md`, "The page".
- **One file at risk** — Flutter's windowing API is experimental and marked `@internal`: a single file of this package imports it,
  and a test fails when another one does.

## Installation

caney needs Flutter `main` at or after the commit `tool/flutter.lock` names, with windowing on (`flutter config --enable-windowing`
or `FLUTTER_WINDOWING=true`): the windowing API is not in stable Flutter. It is not published; depend on a commit:

```yaml
dependencies:
  caney:
    git:
      url: https://github.com/Boriken-Dev/caney.git
      ref: <commit>
```

A web build copies `caney_bootstrap.js`, `caney_splash.css` and `caney_splash.js` into the app's `web/` folder with
`dart run caney:web` (`--check` to verify), loads `caney_bootstrap.js` before `flutter_bootstrap.js` in `index.html`, and calls
`caneyStart()` from `flutter_bootstrap.js` (with optional `viewsReason`, `config` and `engines`). It starts views in Chromium (Chrome
and Edge) and Gecko (Firefox), the engines measured to work; in another browser (Safari), in a frame, or when `viewsReason` returns
a reason, `open` returns null (`lastRefusal` `unavailable`), the content stays in the page, and `AppWindows.webFallback` says why.
A window draws at the pixel ratio of its own screen while it is the one in use.

## Quick start

```dart
import 'package:caney/caney.dart';
import 'package:flutter/widgets.dart';

void main() => WindowsHost.run(const MyApp());

// In a click handler: nothing may be awaited before open, or a browser blocks the pop-up.
void openRun(BuildContext context, String id) {
  final handle = AppWindows.of(context).open(
    WindowRequest(
      kind: 'run',
      title: 'Run $id',
      size: const Size(960, 720),
      builder: (_) => RunView(id: id),
    ),
  );
  if (handle == null) {
    // Show the run in the page itself: AppWindows.of(context).lastRefusal says why.
  }
}
```

## API overview

| Name | Purpose |
| --- | --- |
| `AppWindows` | Opens windows (`open`), lists them, and says why one did not open (`lastRefusal`) |
| `WindowRequest`, `WindowPlacement` | What a window shows and where: `auto`, `window`, `tab` or `inline` |
| `AppWindowHandle` | A window that opened: title, size, `activate`, `close`, `closed` |
| `WindowsHost` | `wrap` an app with its windows, or `run` it, in a browser too |
| `WebWindowFallback` | Why a browser page has no views (`AppWindows.webFallback`): `engine`, `frame`, `start`, `windowing`, `app` |
| `WebWindowingOwner` | The windowing owner a browser installs; Flutter has none for the web |
| `servedBase`, `viewDocument` | Where the page is served from (below `<base href>`), and the view's `ownerDocument`; null off the web |
| `SignInScreen`, `SignInCallbacks`, `SignInResult` | The sign-in screen, one callback per method, and what a callback answers |
| `SignInBrand`, `SignInBackground`, `SignInStep`, `SignInStrings` | The product's name and mark, the background design, the step, the texts |
| `PasskeyAuthenticator` | Passkeys through the platform: the browser's WebAuthn, Windows' webauthn.dll, macOS' AuthenticationServices; not available on Linux |

`AGENTS.md` has the signatures, defaults and the gotchas.

### Sign in

```dart
SignInScreen(
  brand: const SignInBrand(name: 'My app', accent: Color(0xFF1E6FD9)),
  background: SignInBackground.asset('assets/sign_in.jpg'),
  // or a vector drawing, recoloured to the theme: SignInBackground.svgAsset('assets/sign_in.svg', colours: {'#a00001': (s) => s.primaryContainer})
  methods: const [
    SignInMethod(SignInMethodKind.password, 'Password'),
    SignInMethod(SignInMethodKind.passkey, 'Passkey'),
  ],
  callbacks: SignInCallbacks(
    password: (account, password) async =>
        await api.login(account, password) ? const SignedIn() : const SignInRefused('Wrong account or password.'),
    passkey: (account, passkeys) async {
      final assertion = await passkeys.get(await api.passkeyChallenge());
      return await api.verify(assertion) ? const SignedIn() : const SignInRefused('The passkey was not accepted.');
    },
  ),
  onSignedIn: () => navigator.pushReplacement(home),
);
```

The brand can carry a `wordmark` widget under its `mark`; `SignInStrings.heading` is the panel's heading. The button stays off until what
the method needs is entered. `accountHints` sets the account field's autofill hints, `notice` (a `SignInNotice`, with an optional action button) shows a message above the button when the screen
appears (`SignInRefused` takes an action too), `SignInCallbacks.startAgain` adds a "start again" action to a next step, and `SignInBackground.label` draws a picture credit at the
lower start corner when the window leaves room for it. The password field has a show/hide button.

## Development

The Flutter SDK is the commit in `tool/flutter.lock` (Boriken-Dev/flutter mirrors Flutter main):

```bash
flutter pub get
dart format --output=none --set-exit-if-changed .
flutter analyze --fatal-infos
flutter test
```

The browser test builds `tool/browser_test/app` for the web and drives Chromium or Edge headless over the DevTools protocol (or Firefox
headless over WebDriver BiDi with `CANEY_DRIVER=bidi`), typing,
composing and pressing keys in a window that is another view of the app:

```bash
cd tool/browser_test/app && flutter build web --release
cd .. && CANEY_BROWSER=path/to/chromium CANEY_PAGE=app/build/web node popup_view.mjs
CANEY_BROWSER=path/to/chromium CANEY_PAGE=app/build/web node first_paint.mjs
CANEY_BROWSER=path/to/chromium CANEY_PAGE=app/build/web node views_reason.mjs
CANEY_DRIVER=bidi CANEY_BROWSER=path/to/firefox CANEY_PAGE=app/build/web node popup_view.mjs
```

`views_reason.mjs` starts the page in each way the bootstrap decides (the engine list emptied, a frame, no check in the
bootstrap), reads the reason the page and the app give, and checks `open` returns null and opens no window when views are unavailable. `popup_view.mjs` also draws a window on a screen of another scale (emulated) and checks the canvas has one pixel per device pixel and that input lands in the right place.

`first_paint.mjs` serves the page under a path prefix with the content security policy of `tool/web/content_security_policy.txt` and every
request outside its origin blocked, and checks the splash, the first frame and that nothing was refused.

`docs/upstream/` holds the engine change that would make the shims in `lib/src/windows/web_views.dart` unnecessary, ready to send.

### Releasing

This project follows [Semantic Versioning](https://semver.org/) and keeps a
[`CHANGELOG.md`](CHANGELOG.md). Pushing a tag matching `v*` triggers the release workflow: test gate → build (checking the tag
names the version built) → a strict docs build as a gate → GitHub release → publish. The release workflow never deploys the docs
site itself: for a final release its last job dispatches the docs workflow at the tag, which owns every Pages deploy.

## License

MPL-2.0 — see [LICENSE](LICENSE).
