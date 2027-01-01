# caney

[![Version](https://img.shields.io/badge/version-0.0.0--alpha.0-blue.svg)](https://github.com/Boriken-Dev/caney/blob/main/CHANGELOG.md#unreleased)
[![Flutter](https://img.shields.io/badge/flutter-main%203.52.0--1.0.pre--438-blue.svg)](https://github.com/Boriken-Dev/caney/blob/main/tool/flutter.lock)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/Boriken-Dev/caney/blob/main/LICENSE)
[![CI](https://img.shields.io/github/actions/workflow/status/Boriken-Dev/caney/test.yml)](https://github.com/Boriken-Dev/caney/actions/workflows/test.yml)

caney is the shared Flutter app framework of Boriken Dev. **One call opens a window of your app: a native window on the desktop, and
on the web a browser window that is another view of the same running app, with the same state and connections.** Where a browser cannot
do that, `open` returns null and the caller shows the content inline.

## Features

- **Windows on the desktop** — `AppWindows.open` over Flutter's multi-window API on Windows, Linux and macOS, with the main window
  either the stock runner's view or one the app makes.
- **Windows on the web** — `window.open` and `app.addView`, so typing, IME composition, Enter, Tab, shortcuts and focus work in the
  new window as they do in the page, in Chrome, Edge, Chromium, Firefox and Safari on a Mac (typing with an input method is not tested in Safari); a blocked pop-up opens nothing and the caller shows the content inline.
- **The page's address** — `pageRouteInformationProvider()` gives a `Router` the browser's address, history entries, back and forward and the
  router's state where the app's windows are views and the engine keeps no address; it is Flutter's own provider everywhere else.
- **An address that follows the screen** — `ScreenAddress` writes what the app shows into the address and shows what an address names, so that going back in the app goes back in the browser and forward still leads on; `PageStack` is pages one over the other, each with an address. See `lib/src/shell/ADDRESS.md`.
- **One sign-in screen**: `SignInScreen` takes the methods offered (password, one-time code, recovery code, passkey, certificate), a callback
  for each that answers in, refused, wait or next step, a brand and a background design, and works for the web and the desktop: centred
  tabs or a picker, password-manager autofill, passkeys through the platform (`navigator.credentials.get` in a browser, Windows Hello through webauthn.dll, macOS through AuthenticationServices), light and dark, and a
  background picture (or an SVG drawn in the theme's colours) under a panel that keeps 4.5:1 text contrast; a wordmark slot, a button that
  follows what is typed, a show-password toggle, inline refusal notices announced to screen readers, a start-again action and a picture credit.
- **The app's half of a sign-in**: `SignInFlow` turns what a server offers into the screen: loading, "cannot reach the server" with a retry, a later step
  (also when the page is loaded in the middle of one), refusals in words, a waiting sign-in that ends, a factor to set up. The product writes a `SignInBackend`;
  for a host built on [coqui-access](https://github.com/Boriken-Dev/coqui-access), `packages/caney_access` is that backend.
  `SignOutFlow` is the way out: it says where a sign-out could not be confirmed, and offers to try again.
- **A page that paints at once** — a loading splash (the app's mark, light and dark, reduced motion, a live region) that goes at the first
  frame; CanvasKit and the fallback-font address taken from the build, not Google's CDNs; `servedBase()` for where the app is served; and the
  content security policy such a page needs. See `tool/web/AGENTS.md`.
- **Two commands for a build** — `dart run caney:notices` writes the licences of a Rust core's crates and of the app's other native
  parts, which `addLicenses` puts on Flutter's licence page; `dart run caney:fonts` puts the web engine's fallback fonts and a
  monospace face into the app's `web/`. See `tool/web/NOTICES.md` and `tool/web/FONTS.md`.
- **Files and links from any window** — `FileDropArea` and `FilePasteArea` take the files dropped or pasted in whichever window they are drawn, each file to one place, and `WindowsHost` makes a file dropped anywhere else never open in the browser; `pickFiles`, `openLink`, `openLinkWhen` and `saveFile` go through the window the person's click was in (a browser gives a chooser or a tab only to that window), refuse at once when the browser does not count the click, and are `file_selector` and `url_launcher` on a desktop.
- **What a view of another computer needs** — `package:caney/input.dart`: the keys a system takes for itself (Alt+Tab, the Windows key) go to the app while its view has the focus, on Windows, Wayland and in Chrome's and Edge's full screen; the other side's pointer as the pointer; and the pointer locked while its motion is told. The person always gets them back with Ctrl+Alt+Shift+Escape, and a program that hangs keeps no key.
- **Whether the person is there** — `WhenAway` and `personHere` (`package:caney/person_here.dart`): an app locks itself, or sends a notice, when nobody touched the computer for a time, at a lock of the screen or at a sleep, each told once; where a system cannot tell, it says so.
- **A player's picture in any window** — `PictureHost` and `PictureSurface` (`package:caney/playback.dart`): the app keeps its player, and caney shows its picture where a surface is drawn. A texture in every surface at once; a player's own widget (`WidgetPicture`, such as a platform view) in the newest surface, moved with its State (built anew when its surface leaves the tree with none in its place); a browser's `<video>` in the newest surface, waiting in the page and playing on while there is none, shown in a browser window of the app by its captured stream in a muted copy (Chrome, Edge) or moved there (Firefox), with `resume` told where it was when the browser must load it again.
- **A link between two running instances** — `InstanceLink` (`package:caney/instance_link.dart`) over a channel the app gives: two tabs of one origin (`pageChannel`), one stream of a cabuya link (`streamChannel`); named streams, calls, one owner's state followed by the other end, and a hand-over that lets go last (ready, go, have) with the fate of an id asked on a later link. Not for child windows, it proves nobody, and it is not for handing over what may exist only once.
- **One look** — `LookTokens`, a `material_ui` `ThemeExtension` of the semantic colours (`bg`, `surface`, `raised`, `border`, `text`, `muted`, `accent`, `onAccent`, `success`, `warning`, `danger`) and sizes, taken from the theme or derived from its `ColorScheme`; `checkContrast` in `package:caney/testing.dart` names each pair below 4.5:1.
- **Looks, brand and words** — `package:caney/appearance.dart`: a look has a light side and a dark one and makes a whole `ThemeData`, five basic ones come with it, a brand's accent is moved until it reads, words are looked up in several languages (caney's own in English and Spanish), and one builder and one settings group give the person the look, the mode (system, light, dark) and the language. The words, the brand and chord text are plain Dart (`packages/caney_core`) for a program without Flutter.
- **A program in a terminal** — `packages/caney_tui`: drawing, keys and the run of a program, in plain Dart, with the same chord text as a shortcut table. `example/main.dart` is a small one.
- **The pieces of a shell** — `package:caney/shell.dart`: `ShellFrame`, which lays out a window's bars, rail or drawer or phone bar, side pane, panels (beside, a sheet, full screen or a window of their own) and a dock that keeps its state; a rail of sections (icons or labels, groups, entries at the foot, badges, arrow keys, a list that scrolls under the app's own head and foot), `KeptAlive` (a view built when first shown, then kept laid out with its ticker off, never `Offstage`), `SplitPane` and `ResizeDivider` (drag, arrow keys, a spoken value), a side pane, `ShellBreakpoints`, a `ShellLayout` remembered through a `LayoutStore` the app writes, a command palette over items or an async source, a shortcut table with overrides, and one queue of notices. Data and callbacks only, drawn from `LookTokens`, with every word replaceable through `ShellWords`.
- **One file at risk** — Flutter's windowing API is experimental and marked `@internal`: a single file of this package imports it,
  and a test fails when another one does.

## Pictures

![A shell: the sections, a list, a table and a panel](docs/gallery/frame.png)

![Panels beside and under the main view, in the dark look](docs/gallery/panels.png)

![On a phone: the sections in a bar, settings, the sign-in screen](docs/gallery/phone.png)

![A table, settings, shortcuts, a choice, the command palette and notices](docs/gallery/pieces.png)

![Plots: a grid of levels and a series with a range](docs/gallery/plots.png)

![A Markdown text, and code in colours in the dark look](docs/gallery/markdown.png)

`tool/gallery` is an app that shows every widget with the code that makes it; `flutter test tool/gallery/pictures.dart` draws these pictures.

## A new app

```
dart run "caney@{git: https://github.com/Boriken-Dev/caney.git}" create my_app
```

With the `dart` of a Flutter as new as the one below, and nothing else installed. The app has a list with its detail, settings, a command palette,
addresses, light and dark looks, a sign-in to fill in and a passing test, in a few short files to change and delete from.
With `--forms` its settings are drawn from a schema by [guatiao](https://github.com/Boriken-Dev/guatiao); that app is built with Rust and has no web.
`tool/new_app/AGENTS.md` has the options. An app that is there already adds caney as below.

## Installation

caney needs Flutter `main` at or after the commit `tool/flutter.lock` names, with windowing on (`flutter: config: enable-windowing: true`
in the app's `pubspec.yaml`, `flutter config --enable-windowing`, or `FLUTTER_WINDOWING=true`): the windowing API is not in stable Flutter. It is not published; depend on a commit:

```yaml
dependencies:
  caney:
    git:
      url: https://github.com/Boriken-Dev/caney.git
      ref: <commit>
```

A web build copies `caney_bootstrap.js`, `caney_splash.css` and `caney_splash.js` into the app's `web/` folder with
`dart run caney:web` (`--check` to verify), loads `caney_bootstrap.js` before `flutter_bootstrap.js` in `index.html`, and calls
`caneyStart()` from `flutter_bootstrap.js` (with optional `viewsReason`, `config`, `engines` and `engineFiles`: `"build"`, the default, or `"cdn"` for Flutter's own CDNs). It returns a promise that rejects when the start fails, and the splash then says so with a button that loads the page again; it does the same, without stopping, when nothing arrives for `data-slow-seconds`. It starts views in Chromium (Chrome
and Edge), Gecko (Firefox) and WebKit on a Mac (Safari), the engines measured to work; in another browser (every iPhone and iPad
browser is WebKit, and was not measured), in a frame, or when `viewsReason` returns a reason, `open` returns null (`lastRefusal` `unavailable`), the content stays in the page, and `AppWindows.webFallback` says why.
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
| `AppWindowHandle` | A window that opened: title, size, `setPlace`, `activate`, `close`, `closed` |
| `addLicenses` | The file `dart run caney:notices` wrote, on Flutter's licence page |
| `WindowPlace` | Where a window opens, or goes: a point in the work area of a display, where the system has a way |
| `WindowsHost` | `wrap` an app with its windows, or `run` it, in a browser too |
| `WindowPlaces`, `LastWindow` | The windows open again in the size and place they were left in, and, asked for, those of last time open again |
| `WebWindowFallback` | Why a browser page has no views (`AppWindows.webFallback`): `engine`, `frame`, `start`, `windowing`, `app` |
| `WebWindowingOwner` | The windowing owner a browser installs; Flutter has none for the web |
| `pageRouteInformationProvider` | A `Router`'s address and history in a page whose windows are views; Flutter's own provider elsewhere |
| `ScreenAddress`, `AddressStep`, `PageStack`, `StackPage` | The address following what is on the screen, and pages with an address each |
| `servedBase`, `viewDocument` | Where the page is served from (below `<base href>`), and the view's `ownerDocument`; null off the web |
| `SignInScreen`, `SignInCallbacks`, `SignInResult` | The sign-in screen, one callback per method, and what a callback answers |
| `SignInFlow`, `SignInBackend`, `SignInOffer`, `SignInAnswer` | The app's half of a sign-in over a backend: loads the offer, the panels, the later step, the refusals |
| `SignOutFlow` | A sign-out that has to go through: says so while it asks, and where it failed, with Try again |
| `SignInBrand`, `SignInBackground`, `SignInStep`, `SignInStrings` | The product's name and mark, the background design, the step, the texts |
| `FileDropArea`, `FilePasteArea`, `WindowFile` | Take files dropped or pasted in the window they are drawn in (a browser, Windows, macOS and Linux) |
| `clipboardFiles` | The files or the picture a paste would give, for a Paste button (in a browser, pictures) |
| `clipboardWatch`, `readClipboard`, `writeClipboard` | The clipboard as a whole: told when it changes, text, HTML, a picture and files read and written at once, contents fetched only when pasted, a password manager's left alone |
| `SecretText`, `copySecret`, `SecretField` | A password or a key: dots until it is revealed, hidden again by itself, and a copy that is cleared after a while, from a field too |
| `pickFiles`, `pickFolder`, `openLink`, `openLinkWhen`, `saveFile` | Ask for files or a folder, open a link (also one that comes later), save a file, from the window of a click |
| `AppNotifier`, `AppNotice`, `NotifyWhenAway`, `NotifyLeave` | Tell the person from outside the window, and only while no window of the app is looked at (the web, Windows, macOS, and Linux over `dbus`; `unavailable` elsewhere) |
| `PasskeyAuthenticator` | Passkeys through the platform: the browser's WebAuthn, Windows' webauthn.dll, macOS' AuthenticationServices; not available on Linux |
| `PictureHost`, `PictureSurface`, `ElementPicture`, `TexturePicture`, `WidgetPicture` | A player's picture in whichever window: a texture everywhere, a browser's element or a player's widget in the newest surface; `PictureMove` and `PictureRestart` for a move that reloads it |
| `NowPlaying` | What plays, on a browser's media session or Android's: title, pictures, position, and the keys the app answers |
| `KeepAwake` | The screen kept on while held: a browser, Windows, macOS, Android; Linux not tried |
| `LookTokens`, `checkContrast` | The semantic colours and sizes a shell, widgets and an app's theme share, from a `ColorScheme` or the theme's own; a test of their 4.5:1 contrast |
| `AppSection`, `SectionGroup`, `SectionRail` | The sections of an app and the rail that chooses between them: icon or labelled, groups, foot entries, badges, keys, a scrolling list |
| `KeptAlive` | A view built when first shown and kept laid out, ticker off and unreachable, while hidden |
| `SplitPane`, `ResizeDivider`, `SidePane`, `SideRow` | Two panes on either axis with a divider the person drags or moves by keys, and a section's side view |
| `ShellBreakpoints`, `ShellForm` | The widths at which the shell changes form: phone bar, drawer, icon rail, labelled rail |
| `ShellLayout`, `LayoutStore`, `MemoryLayoutStore` | What the shell remembers (section, side widths, panels) as one text in a store the app writes |
| `CommandPalette`, `CommandItem`, `showCommandPalette` | A filtered list of commands, from items or an async source, run from the keyboard |
| `ShortcutTable`, `ShortcutSpec`, `BoundShortcuts`, `chord` | Keyboard shortcuts as one table, with the person's overrides and Command or Control by platform |
| `ShellFrame`, `ShellFrameControl` | The frame of a window over the sections: rail, drawer or phone bar by width, top bar, strips, side pane, panels, dock, status bar, notices |
| `ShellPanel`, `PanelFocus`, `LayoutControls` | A panel at the right or the bottom, the part that takes the work area, and the buttons that place, focus and close it |
| `ShellNotices`, `ShellNoticesScope`, `NoticeView` | One queue of short notices, announced to screen readers, held while the pointer or focus is on one |
| `ShellLook`, `ShellWords`, `ShellWordsScope` | The shell's own colours and sizes from `LookTokens`, and every word it shows, replaceable |

`AGENTS.md` is the index of the API: each part has a file with its signatures, defaults and gotchas.

### The shell's frame

```dart
import 'package:caney/shell.dart';
import 'package:material_ui/material_ui.dart';

final layout = ShellLayout(store: MemoryLayoutStore())..load(); // the frame draws before the text is read

Widget shell() => ShellFrame(
  layout: layout,
  sections: [
    AppSection(id: 'home', label: 'Home', icon: Icons.home_outlined, main: (_) => const Text('Home'),
        side: (_) => SidePane(title: 'Recent', body: ListView())),
    AppSection(id: 'runs', label: 'Runs', icon: Icons.play_circle_outline, main: (_) => const Text('Runs')),
  ],
  topBar: Builder(
    builder: (context) => Row(children: [
      if (ShellFrame.of(context).hasNavigation)
        IconButton(icon: const Icon(Icons.menu), onPressed: ShellFrame.of(context).openNavigation),
      const Text('Workspace'),
    ]),
  ),
  right: ShellPanel(title: 'Assistant', body: (_) => const TextField()), // open with layout.setPanelOpen(PanelSlot.right, true)
  dock: const SizedBox(height: 56, child: Text('Now playing')),          // keeps its state through sections and routes
);
```

The width picks a labelled rail, an icon rail, a drawer or a phone bar; a panel lies beside the main view, over it as a sheet, over the whole
frame, or in a window of its own (its header's button, in the click). What the person changes goes through the `ShellLayout`. A route pushed
from a section stays under the bars and the dock. `lib/src/shell/AGENTS.md` has the rules.

### Files and links

```dart
import 'package:caney/window_files.dart';

// Files dropped on the area, in whichever window it is drawn.
FileDropArea(
  onFiles: (files) async {
    for (final file in files) {
      if ((file.size ?? 0) > 5 << 20) continue; // the size is known before reading
      upload(file.name, await file.readAsBytes());
    }
  },
  builder: (context, over, child) => DecoratedBox(
    decoration: BoxDecoration(border: over ? Border.all() : null),
    child: child,
  ),
  child: const Text('Drop files here'),
);

// In a click handler, with the context of what was clicked:
final answer = await pickFiles(context, accept: ['image/*']);   // PickedFiles, PickCancelled or PickRefused
final opened = await openLink(context, Uri.parse('https://example.com/')); // false: show the address
await openLinkWhen(context, api.makeShareLink());                // a tab is opened in the click, sent when the address comes
await saveFile(context, name: 'report.csv', bytes: bytes);       // a download; on a desktop a dialog, or `folder:` with no dialog
```

A browser opens a chooser or a tab only for the window that has the person's click, so these take the `BuildContext` of what was clicked. A
file dropped on a window where no area takes it does not open in the browser. On Windows each window that has an area takes files dropped
from another program, and Ctrl+V pastes files and pictures into a paste area, through `dart:ffi` with no plug-in; on macOS caney's plug-in
does the same with Cmd+V (tested on a Mac without Metal, so its pixels were never seen: see `tool/desktop_test/MEASURED.md`); on Linux GTK 3 over `dart:ffi`
does the same with Ctrl+V and Shift+Insert (seen in a headless sway on Wayland and X11). `lib/src/files/AGENTS.md` has the rules.

### Telling the person when no window is looked at

```dart
import 'package:caney/notify.dart';

final notifier = AppNotifier(appName: 'Example', appId: 'example');
final away = NotifyWhenAway(notifier: notifier, attended: AppWindows.of(context).attended);
notifier.opened.listen((id) => showJob(id));        // the person chose a notice; the page is in front

// In the click that starts the long job, so a browser takes the question:
onPressed: () async {
  await notifier.ask();                               // given, refused, or unavailable here
  final job = await startJob();
  await job.done;
  await away.show(AppNotice(id: job.id, title: 'Your job finished'));
}
```

On the web a notice is the page's own `Notification`: it shows while the page is behind another tab or minimized, and not at all once the
page is closed. On Windows it is a toast under the app's own application id, registered in the current user's part of the registry at the
first show, with no Start menu shortcut and no plug-in; a click restores and fronts the main window. A toast stays in the notification
centre after the app ends, where nothing opens it, so dispose the notifier before the app exits. `AppNotifier.forget` takes the id away
again. On macOS it is the notification centre (`UNUserNotificationCenter`) through caney's plug-in: the app needs a bundle identifier and,
for macOS to ask the person, a signature (ad hoc is enough) and a place outside the temporary folders; caney becomes the centre's delegate at its first show and passes what is not its own on to the
delegate that was there, so an app with a delegate of its own sets it before then. A click brings the main window forward. On Linux it
talks to `org.freedesktop.Notifications` on the D-Bus session bus through the pure-Dart `dbus` package, honours the server's capabilities
(`body`, `body-markup`, `actions`), and a click presents the main window over GTK 3 `dart:ffi`; whether it comes to the front is the
desktop's rule. The words are on a lock screen, so they hold nothing the person did not ask to show. Other platforms answer `unavailable`
for now. `lib/src/notify/AGENTS.md` has the rules.

### Sign in

![The sign-in screen in the dark look](docs/gallery/sign_in.png)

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
      // A PasskeyRequest whose `origin` is the app's own word for its server.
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

### Sign-in flow

`SignInFlow` does what each app otherwise does by hand around `SignInScreen`. A whole example with a small backend (here in memory; yours
calls your server, and anything that fails throws):

```dart
import 'package:caney/sign_in.dart';
import 'package:material_ui/material_ui.dart';

/// Password `open sesame`, then the code `123456` (or a recovery code) within five minutes.
class DemoBackend extends SignInBackend {
  static const _next = SignInOffer(
    methods: ['totp', 'recovery_code'],
    next: true,
    endsIn: Duration(minutes: 5),
  );
  bool _waiting = false;

  // A page loaded in the middle of a step gets the step back.
  @override
  Future<SignInOffer?> offer() async =>
      _waiting ? _next : const SignInOffer(methods: ['password']);

  @override
  Future<SignInAnswer> password(String account, String password) async {
    if (password != 'open sesame') return const SignInDenied('failed');
    _waiting = true;
    return const SignInMore(_next);
  }

  @override
  Future<SignInAnswer> code(String code, {required bool recovery}) async {
    if (code != '123456') return const SignInDenied('failed');
    _waiting = false;
    return const SignInDone();
  }

  @override
  Future<void> startAgain() async => _waiting = false;

  // A passkey asks the server for WebAuthn's options, the device for the assertion, and posts it:
  // The origin is the address of the server as the app knows it, never one from an answer.
  //   final request = PasskeyRequest.fromJson(await fetchOptions(), origin: 'https://portal.example');
  //   final assertion = await authenticator.get(request);
  //   final ok = await post(assertion.toJson());
}

void main() => runApp(
  MaterialApp(
    home: SignInFlow(
      backend: DemoBackend(),
      brand: const SignInBrand(name: 'My app'),
      onSignedIn: () => debugPrint('signed in'),
      // Optional: the app's own words for a refusal, told by the method just tried.
      reasonText: (reason, method) => reason == 'failed' && method == SignInMethodKind.totp
          ? 'That code is wrong.'
          : const SignInStrings().refusal(reason, method) ?? 'Sign in was refused.',
    ),
  ),
);
```

`passkey` takes `PasskeyAuthenticator.platform` unless `SignInFlow.passkeys` is given. A new `backend` makes the flow begin again with its
offer; `frame` wraps every panel (for an app's own "another node" button); `onSetUp` is the button of a step that needs a code set up.
`lib/src/sign_in/AGENTS.md` has the rules.

A sign-out that did not go through leaves the session standing, so the flow would sign the same person back in. Show `SignOutFlow`
in its place until the server has confirmed:

```dart
SignOutFlow(
  brand: const SignInBrand(name: 'My app'),
  // Your request: return once the session has ended (a 401 too), throw when it may not have; end it when `givenUp` completes.
  signOut: (givenUp) => api.signOut(givenUp),
  onSignedOut: showSignIn,
)
```

## Development

The Flutter SDK is the commit in `tool/flutter.lock` (Boriken-Dev/flutter mirrors Flutter main):

```bash
flutter pub get
dart format --output=none --set-exit-if-changed .
flutter analyze --fatal-infos
flutter test
flutter test --platform chrome test/*_web_test.dart      # the tests that need a browser
flutter test --run-skipped test/create_app_test.dart     # makes an app, analyzes and tests it
flutter test tool/gallery/pictures.dart                  # draws the pictures of this page
flutter test tool/benchmark/shell.dart                   # counts builds and times frames of a shell with a long list
```

The browser test builds `tool/browser_test/app` for the web and drives Chromium or Edge headless over the DevTools protocol (or Firefox
headless over WebDriver BiDi with `CANEY_DRIVER=bidi`, or Safari on a Mac through its own `safaridriver` with `CANEY_DRIVER=webdriver`),
typing, composing and pressing keys in a window that is another view of the app:

```bash
cd tool/browser_test/app && flutter build web --release
cd .. && CANEY_BROWSER=path/to/chromium CANEY_PAGE=app/build/web node popup_view.mjs
CANEY_BROWSER=path/to/chromium CANEY_PAGE=app/build/web node first_paint.mjs
CANEY_BROWSER=path/to/chromium CANEY_PAGE=app/build/web node start_failure.mjs
CANEY_BROWSER=path/to/chromium CANEY_PAGE=app/build/web node views_reason.mjs
CANEY_BROWSER=path/to/chromium node ending_check.mjs      # a run leaves no process of its browser
CANEY_BROWSER=path/to/chromium CANEY_PAGE=app/build/web node window_calls.mjs
CANEY_BROWSER=path/to/chromium CANEY_PAGE=app/build/web node window_files.mjs
CANEY_BROWSER=path/to/chromium CANEY_PAGE=app/build/web node clipboard.mjs          # on Linux with no display
CANEY_BROWSER=path/to/chromium CANEY_PAGE=app/build/web node secret.mjs             # elsewhere with a stand-in for the clipboard
CANEY_BROWSER=path/to/chromium CANEY_PAGE=app/build/web node notify.mjs
CANEY_BROWSER=path/to/chromium CANEY_PAGE=app/build/web node address.mjs
CANEY_BROWSER=path/to/chromium CANEY_PAGE=app/build/web node screens.mjs
CANEY_BROWSER=path/to/chromium CANEY_PAGE=<a new app>/build/web node new_app_tabs.mjs   # the page of an app that create made
CANEY_DRIVER=bidi CANEY_BROWSER=path/to/firefox CANEY_PAGE=app/build/web node popup_view.mjs
CANEY_DRIVER=webdriver CANEY_BROWSER=http://127.0.0.1:4467 CANEY_PAGE=app/build/web node popup_view.mjs
CANEY_BROWSER=http://127.0.0.1:4467 CANEY_DEVICE=udid CANEY_PAGE=app/build/web node ios_views.mjs   # a booted iPhone or iPad simulator
CANEY_BROWSER=path/to/browser CANEY_PAGE=app/build/web node mac_paste.mjs                           # on a Mac
```

The line with `webdriver` is for Safari: run it on the Mac itself, in the login session of an account that has turned on Safari's remote automation (`safaridriver --enable`), with `safaridriver -p 4467` already running there (the address is the one the driver answers on, or
the path of `safaridriver` to have it started). A case Safari cannot be driven to do (an input method's composition, another screen
scale, a pop-up with no click behind it) prints "not measurable here" and is counted apart from the passes and the failures. Safari
shows a prompt before a page reads text another page copied, which no driver answers, so the test reads the Mac's clipboard with
`pbpaste` instead; keep the Mac's screen unlocked while it runs.

`start_failure.mjs` starts the page with a file missing or held back, an unknown option, another script's failure and the app's own words, and
reads what the splash shows (the failed or slow words and the reload button). `window_calls.mjs` prints a table of what a browser does with `window.open`, links, downloads and file choosers made from a click in a page's view and a pop-up's view. `window_files.mjs` drops, pastes, picks, opens links (also ones that come later) and saves from the page and from a window of its own, and prints which inputs are the browser's own and which the test makes. `notify.mjs` shows real notices from the page, with the permission set through the driver, and reads back what the browser showed, withdrew and told; a case a headless browser cannot be made to do is printed as a skip with its reason. `views_reason.mjs` starts the page in each way the bootstrap decides (the engine list emptied, a frame, no check in the
bootstrap), reads the reason the page and the app give, and checks `open` returns null and opens no window when views are unavailable. `popup_view.mjs` also draws a window on a screen of another scale (emulated) and checks the canvas has one pixel per device pixel and that input lands in the right place.

`ios_views.mjs` runs the page in Safari of a simulated iPhone or iPad, as one view and then with views asked for. `mac_paste.mjs` pastes files copied
as Finder copies them, with Cmd+V, in a browser with windows; it uses the system's clipboard and puts its text back.

`address.mjs` drives a `Router` over `pageRouteInformationProvider()`: a link into the app, navigation, replacement, back and forward, a
hash typed, a reload with the router's state, the path strategy under a prefix, a navigation made in a pop-up, and the page in one view.

`screens.mjs` drives `ScreenAddress` and `PageStack` against the browser's history: back and forward, two backs at once, Back held down, a
reload, a typed address, a dialog with an address, a remote's Back keys and a restored tab.

`places.mjs` sizes a pop-up, closes it and opens it again, in the same page and after a reload.

`first_paint.mjs` serves the page under a path prefix with the content security policy of `tool/web/content_security_policy.txt` and every
request outside its origin blocked, and checks the splash, the first frame and that nothing was refused.

`tool/desktop_test/app` is a small app of two windows that draws the file and link calls (`flutter build windows`, `flutter build macos`, `flutter build linux`).
No script there opens a window on the screen unless it is told to: on Windows with `-Shown`, on macOS with `--shown`. `end.ps1`, `close.ps1`, `files.ps1` (`-Hidden`) and
`person.ps1` (`-Play`) can run on a desktop that is never shown, as `life.ps1`, `one_app.ps1` and `anywhere.ps1` always do, `check_linux.sh`, `tray_linux.py` and
`check_gnome.sh` have a display of their own, and `tray.ps1` runs only where it is told the computer's name.
`tool/desktop_test/check.ps1 -Shown` runs its own checks of drops and pastes in both windows, with no pointer and no key of the person's, and
calls the windows' drop targets from another process (`-Runs 20` for twenty runs).
`tool/desktop_test/notify.ps1 -Shown` shows, replaces and withdraws silent toasts and reads them back from Windows' history, clicks one while the
main window is minimized, and removes what the check's application id left in the registry. `tool/desktop_test/places.ps1 -Shown` opens the app's windows on the
screen, moves, sizes and maximises them and starts the app again to see where they are: run it while nobody works at the computer. On a Mac,
`sh tool/desktop_test/check_macos.sh --shown` checks caney's drop view, pasteboard reader and notices in a plain AppKit window
(`tool/desktop_test/macos_native`) and then runs the app's own checks (`--runs 5`), and `sh tool/desktop_test/restart_macos.sh --shown` hot restarts
the debug app and checks it again; the general pasteboard is left alone, and notices go through a stand-in centre that asks nobody.
`check_macos.sh --only fullscreen` takes both windows into full screen and back by the app's call, the menu and the green button.
`check_macos.sh --only clipboard` copies and pastes between the app and another program, on a pasteboard of its own; `check_linux.sh --only clipboard` does so in its
headless desktop, and `clipboard.ps1` on Windows with the clipboard of the person who starts it, which it asks for and puts back.
`check_macos.sh --only lock` asks for motions of the mouse and says what macOS does with one parted from its pointer (`--no-motion`: what needs none).
`check_macos.sh --centre` only reads the real centre's settings. Where the Mac has no Metal device the app runs over a stand-in that draws nothing
(`tool/desktop_test/macos_no_metal`), loaded into the test app alone.
On Linux, `sh tool/desktop_test/check_linux.sh --flutter <flutter root>` builds the native helpers of `tool/desktop_test/linux_native` and runs the
app's (`flutter build linux`) drops, pastes and notices in a headless sway with Xwayland, in a namespace of its own and on a private
D-Bus session bus, on Wayland and X11 (`--runs 10` for ten runs); it uses no display, bus or input of the person's.
`bash tool/desktop_test/check_gnome.sh` runs the same app on GNOME Shell over an Xvnc display of its own: files dragged and copied from
GNOME's file manager, and a click on the banner GNOME draws for a notice.
`tool/desktop_test/notify_linux_bus_test.dart` runs Linux notices against a stand-in `org.freedesktop.Notifications` server inside a
private `dbus-run-session` (`tool/desktop_test/dbus_session.conf`).

`docs/upstream/` holds the engine change that would make the shims in `lib/src/windows/web_views.dart` unnecessary, ready to send.

### Releasing

This project follows [Semantic Versioning](https://semver.org/) and keeps a
[`CHANGELOG.md`](CHANGELOG.md). Pushing a tag matching `v*` triggers the release workflow: test gate → build (checking the tag
names the version built) → a strict docs build as a gate → GitHub release → publish. The release workflow never deploys the docs
site itself: for a final release its last job dispatches the docs workflow at the tag, which owns every Pages deploy.

## License

MPL-2.0 — see [LICENSE](LICENSE).
