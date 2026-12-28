# Windows, the page's address and the web

## Windows

```dart
enum WindowPlacement { auto, window, tab, inline }
enum WindowRefusal { inline, unavailable, blocked }
enum WebWindowFallback { engine, frame, start, windowing, app }

class WindowRequest {
  const WindowRequest({
    required String kind,            // what the window shows ('run')
    required String title,
    required WidgetBuilder builder,  // draws the window, in this isolate, from this app's objects
    Size size = const Size(960, 720),
    Map<String, String> args = const {},
    WindowPlacement placement = WindowPlacement.auto,
    VoidCallback? onClosed,          // once, whoever closed the window; the window is no longer in `windows`; an error it throws is reported
  });
}

abstract interface class AppWindows implements Listenable {
  static AppWindows of(BuildContext context);        // asserts there is one
  static AppWindows? maybeOf(BuildContext context);
  bool get available;                                // can this platform open a window of its own
  List<AppWindowHandle> get windows;                 // oldest first, without the main one
  MainWindowHandle? get main;                        // the main window made in Dart; null for a stock runner's, on a page and a phone: LIFE.md
  WindowRefusal? get lastRefusal;                    // why the last open returned null; null after one that opened
  WebWindowFallback? get webFallback;                // why a browser page's windows are not views; null where they are, and off the web
  ValueListenable<bool> get attended;                // whether any window of the app has the keyboard focus
  AppWindowHandle? open(WindowRequest request);      // synchronous; null means: show the content inline
  Widget host(Widget app);
  void dispose();                                    // closes every window
}

abstract interface class AppWindowHandle {
  String get id; WindowRequest get request;
  WindowPlacement get placement;                     // window or tab: what actually opened
  String get title; Size get size;                   // Size.zero once gone
  bool get isClosed; Future<void> get closed;
  void setTitle(String title); void setSize(Size size);
  void activate();                                   // a browser may ignore it
  void close();                                      // twice does nothing; never stops what the window showed
}

abstract final class WindowsHost {
  static Widget wrap(Widget app, {AppWindows? windows, WindowPlaces? places});   // places: not beside windows of the app's own
  static void run(Widget app, {MainWindow? mainWindow, WindowPlaces? places});
}
class MainWindow { const MainWindow({required Size size, required String title, VoidCallback? onClosed,
    bool startShown = true, MainClosing closing = MainClosing.quits, bool minimizeHides = false, Future<void> Function()? lastWork}); }   // the last four: LIFE.md
Future<bool> quitApp();   // ends the app in good order: LIFE.md

final class WindowPlaces {                          // remembers the windows' size and place; see "Size and place"
  WindowPlaces(LayoutStore store, {void Function(Object error, StackTrace stack)? onError});
  Future<void> load();                               // to wait for before run, with a store that is not a SyncLayoutStore
}

class CloseGuard extends StatefulWidget {          // asks before the window it is drawn in closes
  const CloseGuard({required bool Function() holds, required Future<bool> Function(BuildContext context) ask, required Widget child});
}

abstract interface class WindowFullscreen implements ValueListenable<bool> {   // value: what the window says, not what was asked
  static WindowFullscreen? of(BuildContext context);  // the window this widget is in; null where it cannot be asked
  void request(bool on, {Display? display});          // may be refused: value stays, nothing is thrown
}
```

- `open` is synchronous: a browser opens a pop-up only inside the click that asked, so call it from the handler and `await`
  nothing first.
- `placement`: `auto` is a native window on the desktop, a browser window that is another view of the running app on the web, and
  null elsewhere. `tab` is a browser tab on the web and a window elsewhere. `inline` never opens: `open` returns null.
- `WindowsHost.wrap` is for the stock runner: its one view is the main window and the windows are drawn beside the app
  (`ViewAnchor`), so a window's `builder` sees what is above the app and not the app's own `Theme` or `Directionality`: wrap its
  content in the app's. `run` with `mainWindow` makes the main window in Dart, as Flutter's `WindowManager` does, and exits the
  app when it closes unless `onClosed` says otherwise. `run` calls `WidgetsFlutterBinding.ensureInitialized`, and has an open menu of caney take the system's Back before
  anything of the app hears of it (`../shell/PIECES.md`); `wrap` does not.
- **Full screen** is the window's own: `WindowFullscreen.of` finds the one of the window the widget is drawn in, so a panel that moved out to a window
  asks that window; ask again after a move. One window has one. It is null on a phone and in the main window a stock desktop runner makes
  (`run` with a `mainWindow` makes one that can). Listeners hear a change made by the person or the system too. `display` is honoured by Flutter on
  Windows only. In a browser it is the document's: the request has to come from the click or key itself, the browser's own F11 is not seen, and it is
  null where the page may not (`fullscreenEnabled`). `PanelPlacement.fullScreen` is another thing: a panel over the frame, inside the window.
  Measured with `tool/browser_test/fullscreen.mjs` (the test app with `?fullscreen`; 5 cases, headless) in Chrome 159, Edge 159 and Firefox 162, and on
  Windows 11 ARM64 with the desktop test app (`CANEY_DESKTOP_MAIN=dart CANEY_DESKTOP_FULLSCREEN=FOLDER`; 30 points twice): the main window and an opened
  one fill the screen and return to their size. Flutter tells of the change there before the window says it, so listeners are told once it does. On
  Linux with `check_linux.sh --only fullscreen` (88 checks, 6 runs, in a headless sway 1.11): both windows, on Wayland and under Xwayland (software
  renderer), in and out by the call and by sway's own toggle, `value` right, size and place back after. On macOS 15.7 with
  `check_macos.sh --only fullscreen` (54 checks, 5 runs, over a Metal device that draws nothing): both windows, in and out by the call, by a menu item
  that sends `toggleFullScreen:` and by the green button, `value` right and told once each way, size and place back after. **macOS animates the change and drops a
  request made before it has ended**: `value` then stays as it is, so ask again. Not measured: a Linux desktop other than sway, two displays, pixels on a Mac.
- **`CloseGuard`** asks when a person closes its window while `holds()` is true: `ask` shows the app's own question in that window (`showShellDialog`), and true lets it close.
  It goes with its widget, so a panel sent out to a window guards that window. A second close while the question is open asks nothing more. Quitting the app, or closing a main window whose closing ends it, asks every
  window in turn, and one refusal keeps all. `AppWindowHandle.close` asks nothing. An `ask` that throws is reported and the window closes.
  - In a browser a page may only have the browser ask, in the browser's words: `ask` is not called there, `holds` is asked for the window, and for the page of every window (they go with it). A browser asks only for a
    page the person has used, and a phone's may not ask at all. The page listens for it only while a guard is there.
  - With `wrap`, Windows asks for the runner's window only when it is the last one open: an app that keeps others open beside it makes its main window with `run(mainWindow:)`.
  - Measured on Windows 11 (Arm64) with `tool/desktop_test/close.ps1`: WM_CLOSE posted to a second window and to the main one, the runner's and one made in Dart: 7 points each. On Linux only that a window nothing guards closes (`check_linux.sh --only places`). Not measured: a guard on Linux, macOS (Cmd+Q).
- On macOS `wrap` offers no windows (`open` gives null, `lastRefusal` `unavailable`): the engine takes a second view only when the
  runner made none before Dart ran, and throws otherwise. An app with windows there has a runner that starts the engine alone
  (`dart run caney runner` makes it of Flutter's own, for Windows too: `tool/new_app/AGENTS.md`) and calls `run` with `mainWindow`. Such a runner should not end the app when its last window
  closes (`applicationShouldTerminateAfterLastWindowClosed`): a hot restart closes the windows Dart made, and the main window's
  closing ends the app itself.
- On Linux the stock runner serves both: the engine starts when the runner's `FlView` is realized, and with `run(mainWindow:)` that
  view draws no frame, so the runner's window, shown at the first frame, is never shown and the main window is the one Dart made
  (closing it ends the app with exit code 0). No change to the runner is needed. Seen in `tool/desktop_test/check_linux.sh`.
- **On X11, Flutter's engine drawing with OpenGL ended the app as a second window opened** (`BadAccess` from GLX) on each virtual X server
  tried: 5 of 5 starts under Xvnc on x86-64 (Mesa 25.2, software drawing), and under Xwayland in a headless sway. One window ran there,
  and two ran with the engine's software renderer (`FLUTTER_LINUX_RENDERER=software`, with Impeller off in a release runner, as
  `tool/desktop_test/app/linux/runner/my_application.cc` does). Not tried: an X server with a graphics card. On Wayland two windows run.
- **On Wayland an app may stop for good as a window opens or is resized: a fault of Flutter's engine at the commit of `tool/flutter.lock`, fixed in a newer one.** What a person sees: a
  window at its old size in a corner of its place, or one with nothing in it, that hears no key and no press; the process lives on. The raster thread presents a frame with the
  view's lock held (`fl_view_renderer_subsurface.cc`, `fl_view_renderer_subsurface_present_layers`) and waits in the driver for a buffer; GTK's thread waits for that lock in the
  view's size-allocate, and only its next commit would give the buffer back. A plain Flutter app does the same, without caney. Tiled windows meet it most, as the compositor resizes
  each as it opens; floating ones have hung as they opened too, more rarely.
  - The way out is a Flutter with "Fix deadlock presenting to a Wayland subsurface" (flutter/flutter#196945): 3.52.0-0.1.pre and later, 3.50.2 and later of the stable ones.
  - Until then `FLUTTER_LINUX_RENDERER=software` in the environment, set before the app starts, takes that code out: for checks on a machine with no screen, or a computer with
    no graphics card. It is no answer for one that has a card, where others have reported the hang too (flutter/flutter#196529).
  - caney does nothing about it: a window that already runs hangs as well when it is resized, so no choice of its first size helps.
  - `MEASURED.md` beside `tool/desktop_test/check_linux.sh` has the counts.
- **On Linux with the runner's main window (`wrap`), the first press in a second window may lose the focus it gave**: Flutter's engine watches the runner's window alone and calls the app
  inactive as that one is left, so Flutter takes the focus out of what was pressed. A second press gives it back. Not with a main window made in Dart (`run(mainWindow:)`): take that one
  for an app of several windows.
- `wrap` and `run` also answer every drag of files over the page and over each browser window of the app, with or without a `FileDropArea` there: see `lib/src/files/AGENTS.md`.
- Closing the main window of a `wrap`ped app is the platform's business; closing any other closes only that window.
- On Windows every window, one made in Dart too, shows the app's icon number 101 (`IDI_APP_ICON` in `windows/runner/Runner.rc`) in its title bar, the taskbar and Alt+Tab. Give the `.ico` a 24 px picture beside 16, 32, 48 and 256: the title bar
  takes it at 150 %, and the one of Flutter's template has none.
- **An app that ends itself on Windows** (`ServicesBinding.instance.exitApplication`) closes its other windows as the engine ends, and each `onClosed` runs then, with no time left for what it would await. With Flutter's stock runner that end is a crash
  (0xC000041D) without caney: the runner destroys its view first and goes on handing its window's messages to it. `run` and `wrap` have the runner's window answer nothing from then on; it is known by its class, `FLUTTER_RUNNER_WIN32_WINDOW`,
  so a runner whose `kWindowClassName` was changed keeps the fault. There one line in `windows/runner/flutter_window.cpp` mends it, whatever the class is called: `FlutterWindow::~FlutterWindow() { flutter_controller_ = nullptr; }`. `exit()` of `dart:io` closes nothing and calls nothing.

### Size and place

```dart
void main() => WindowsHost.run(
  const MyApp(),
  mainWindow: const MainWindow(size: Size(1280, 800), title: 'My app'),
  places: WindowPlaces(fileLayoutStore('$folder/windows.json')),   // a page: browserLayoutStore('windows'), from package:caney/web.dart
);
```

- A place is written half a second after the last change, and at the end what is not written yet, which the app waits for. **`exitApplication(AppExitType.required)`, and on Windows a person's closing of the stock
  runner's window with another open, wait for nothing**: a change of the last half second is lost there. `quitApp` and a main window made in Dart keep it.
- Nothing is remembered without a `WindowPlaces`, and it writes to its store alone. Give it a store of its own, not `ShellLayout`'s: each keeps one text.
  `LayoutStore`, `SyncLayoutStore`, `MemoryLayoutStore` and `fileLayoutStore` are in `windows.dart` too.
- The main window made in Dart has a place of its own, and opened windows have one for each `WindowRequest.kind`: windows to be told apart (one a computer, say) need kinds of their own.
  64 kinds are kept, the ones used last. While one of a kind is open, another of it opens in the size alone. A tab has none, and the main window of a stock runner (`wrap`, or `run` with no
  `mainWindow`) is the runner's.
- The size asked for stands until the window is changed, so an app may ask for another in a later version. A change is written half a second after the last one, and as the window closes;
  the app does not end by its main window's closing or `Cmd+Q` before it is written (2 seconds at most). A window that is maximised keeps the size and place it goes back to; one that is
  minimised or full screen keeps what it had, and opens plain.
- A window opens where it was while its top can be taken hold of on some display. Otherwise (a display taken away, a title bar out of reach) it is moved whole into the work area of the nearest one, no
  larger than that; what was kept stays, so it is back in its place when the display is. The size is in logical pixels, whatever the scale of the display.
- A store that fails is told to `onError` and nothing is thrown; a text that could not be read is asked for again before anything is written over it, and one that is no such text counts as none.

| | Size | Maximised | Place |
| --- | --- | --- | --- |
| Windows | yes | yes, once the first frame is shown | yes |
| Linux, X11 | yes | yes | yes |
| Linux, Wayland | yes | yes (not run) | no: Wayland tells no program where its windows are |
| macOS | yes | yes, zoomed | no: not asked for, macOS opens it where it likes |
| A browser's pop-up | yes | no: a page is not told | no |

- On Windows Flutter tells an app of a size and of the focus, not of a move: a move alone is kept with the next of those, or as the window closes. An app that is killed loses it.
- What was run and what was not: `tool/desktop_test/MEASURED.md` and `tool/browser_test/MEASURED.md`, "Size and place".

### The page's address

```dart
PlatformRouteInformationProvider pageRouteInformationProvider();   // for MaterialApp.router or a RouterConfig; dispose it with the app
// package:caney/testing.dart, not in caney.dart: the same provider over an address a test keeps (null: the route in memory alone)
PlatformRouteInformationProvider addressRouteInformationProvider(PageAddress? address);
abstract interface class PageAddress {
  String get route; Object? get state;                 // the entry shown: its route, `/` for none, and its history.state
  void push(Object? state, String route); void replace(Object? state, String route);
  VoidCallback listen(VoidCallback popped);            // another entry is shown: back, forward, an address typed; returns the stop
}
```

- In a browser page whose windows are views (`caneyStart`) the engine has no implicit view and keeps no address: this provider keeps it
  through the page's URL strategy (hash by default, the app's `usePathUrlStrategy()` or its own; a `<base href>` prefix works with the
  path strategy). Everywhere else (a desktop, a phone, a page of one view) it is Flutter's own `PlatformRouteInformationProvider` at
  `defaultRouteName`, so an app writes no platform test.
- The first route is the address's, `/` for none or for one that is no URI (`//x:y`); a query that is not UTF-8 is compared as text. A navigation (`navigate`, or a new route) adds one history entry; a replacement
  (`neglect`, or the same route: path, fragment and the query in any order) adds none. Back, forward and an address typed give the app
  the route, and nothing is written in answer.
- The router's `state` is kept as JSON text under `caneyRouteState` in the entry's `history.state` and given back on back, forward and a
  reload. Other members of an object another script keeps there stay; a `history.state` that is not an object is left as it is, and that
  entry keeps no router state.
- A null strategy (the app turned addresses off): nothing is read or written; the routes stay in memory.
- A navigation made in a browser window of the app writes the page's address; the window's own address does not change.
- `dispose` lets go of the `popstate` listener. Nothing of the web reaches a desktop or phone build.
- Not covered: `Navigator.pushNamed` without a `Router`. The engine writes the address only for its implicit view, so in a page of views a
  `Navigator` of named routes changes nothing in the address and the first route is `/`.
- What was measured, and where: `tool/browser_test/MEASURED.md`, "The page's address".

## The web

- Start the engine in multi-view mode with `tool/web/caney_bootstrap.js` (loaded before `flutter_bootstrap.js` in `index.html`;
  copied with `dart run caney:web`) and call `caneyStart(options)` from `flutter_bootstrap.js`. It defines `window.caneyStart`
  alone and sets `window.caneyMultiView`, `caneyApp` (the engine's `FlutterApp`), `caneyMainView` and `caneyViewsReason` (`views`,
  `engine`, `frame`, `app`, or another reason from `viewsReason`). `caneyStart(options)` takes optional fields and returns a promise (below); an unknown
  option rejects it with an `Error` naming the option:
  - `viewsReason: () => string | null`: asked before caney's own checks; a reason means no views, null leaves the decision to them.
    `?caney_windows=views` does not pass over it.
  - `config: { ... }`: what the engine's loader and `initializeEngine` take (`canvasKitBaseUrl`, `fontFallbackBaseUrl`, ...), over
    what caney sets itself.
  - `engineFiles: "build" | "cdn"`: where the engine's own files come from, `"build"` by default (see Engine files); another value is an
    `Error` naming it. `config` goes over either.
  - `engines: [...]`: the engines to start views in, replacing `measuredEngines` (`["Chromium", "Gecko", "WebKit"]`: Chromium by
    `navigator.userAgentData.brands`, Gecko by `typeof window.mozInnerScreenX === "number" && CSS?.supports?.("-moz-orient", "vertical")`
    — Firefox and other Gecko browsers such as LibreWolf, Waterfox, Zen and Tor Browser; false in Chromium, WebKit/Safari and Firefox on iOS —
    and WebKit by `typeof window.safari === "object" && typeof window.GestureEvent === "function" && typeof window.TouchEvent === "undefined"
    && navigator.maxTouchPoints === 0`: Safari on a Mac; false in Chrome, Edge and Firefox on Windows and in Safari of a simulated iPhone and iPad
    (measured: an iPad's calls itself a Mac's, but has `TouchEvent`, 5 touch points and no `safari` object)).
  The promise resolves when the app's view is added and rejects with what failed in the chain `caneyStart` waits on itself: the check of
  the options, the loader, `initializeEngine`, `runApp`, `addView`. It also dispatches `caney-load` with `detail` `failed`, which the splash
  shows, and logs nothing: an app that ignores the promise gets the browser's one report of an unhandled rejection, and one that handles
  it, none. What other scripts do (`error`, `unhandledrejection` on the window) is not the app's and is not watched. A script that fails
  to load never reaches the chain: the loader puts no error handler on its script tag, so a missing `main.dart.js` leaves it unsettled
  (the splash's slow state covers it); a missing CanvasKit file rejects `initializeEngine` and fails the start.
  Without `caneyStart`, in an engine not on the list (a browser on iOS or iPadOS), in a frame, or when `viewsReason` returns a reason, the page is one
  view and `AppWindows.open` returns null (`lastRefusal` `unavailable`). `?caney_windows=views` asks for views in an engine not on
  the list (not in a frame, and not past `viewsReason`).
  An iPhone or iPad stays one view: a window is a tab there, never beside the page, and a real device, its keyboard and an input method were not
  measured. What was seen in the simulator with the views asked for is in `tool/browser_test/MEASURED.md`.
- `AppWindows.attended` answers for the page and every window it opened, where `document.hasFocus()` answers for one document: read it
  to decide whether to notify the person. A gain of the focus is told at once, a loss 60 ms later, so going from one window of the app to
  another tells nothing. **The app's other tabs count**: those of the same browser, origin and base address, so a notice is not shown, and is withdrawn, in every tab
  while one is looked at. The tab in front holds a shared Web Lock (`caney:attended:<base path>`), which the browser takes back however the tab ends; a page that is not secure has no locks and counts itself alone. On a desktop it is the app's lifecycle (`resumed`), which the engine keeps for all its windows together (read
  in the engine's source for Windows, not run in an app of two windows on any desktop). **On Windows it is false while the session is
  locked** (a window made there keeps the focus): each read asks `WTSQuerySessionInformationW(WTSSessionInfoEx)` for `SessionFlags`, with no
  window procedure or hook, and while a listener is there and a window claims the focus a timer looks every 2 seconds, so a lock or an unlock
  is told within that. A failed call says unlocked. Read on Windows 11 (Arm64) in an unlocked and in a locked session, each answered right; a change while a window listens was not watched. Nothing
  of it is in the web build, Linux or macOS.
- `AppWindows.webFallback` says why a browser page has no views; null where its windows are views, and off the web. What an app may do:
  - `app`: the app's `viewsReason` refused views on this page (for example `"app"`). Show content inline.
  - `engine`: the browser's engine is not on the list. The app shows content inline, or passes `engines` to `caneyStart` after
    measuring it itself.
  - `frame`: the page is in a frame, where the shims do not apply. Show content inline.
  - `start`: the engine was not started in multi-view mode by `caneyStart`: no `caney_bootstrap.js`, `caneyStart` was not called,
    or an unknown reason. Run `dart run caney:web` and call `caneyStart` from `flutter_bootstrap.js`.
  - `windowing`: Flutter's windowing is not on in this web build; `flutter config --enable-windowing` and build again.
  `InlineWindows(webFallback:)` and `AppWindowList.webFallback` carry it for windows an app makes itself.
- `WebWindowingOwner(ViewWindowFactory)` is Flutter's `WindowingOwner` for a browser: `WindowController` opens a pop-up (or a tab)
  and adds a view to it, a dialog, popup or tooltip controller throws `UnsupportedError`. `WindowsHost` installs it; do not.
  `ViewWindowFactory.open` returns null when the browser blocked the window and the owner throws `WindowBlockedException`.
- A pop-up is named `caney-window-<random>-<n>`: the random part is made once for the page (`Random.secure`), so a page that another page opened cannot guess a name and be handed a window by `window.open`. The shims let go of a window when it closes.
- Shims in a pop-up view (`web_views.dart`): keys re-dispatched on the opener's window (Tab is always prevented in the pop-up, a
  key the framework handled is prevented whenever the engine cancels the copy, which is a microtask after the dispatch; every other
  key keeps the browser's behaviour, so a text field's paste key pastes natively and an app that reads the clipboard for it pastes once),
  `selectionchange` forwarded, `instanceof` widened for `KeyboardEvent`, `CompositionEvent`, `InputEvent`, `PointerEvent`,
  `HTMLInputElement` and `HTMLTextAreaElement`, the opener's `activeElement` following the window focused last,
  `visibilityState` and `requestAnimationFrame` served from a visible pop-up while the opener is hidden, and `navigator.clipboard`
  `readText`/`writeText` calls refused with `NotAllowedError` retried from the focused activated pop-up (for Firefox, which requires
  transient user activation in the calling document), and the app's focus: the engine takes the app's lifecycle from the opener window's
  `focus` and `blur` alone, and the framework puts the primary focus away while the app is not resumed, so the opener's `blur` as a
  pop-up is used and its `focus` as the person comes back would leave the pop-up's field without the keyboard until it is clicked again.
  Once a pop-up has been opened, the opener's own `focus` and `blur` are held back, from an app's own listeners on `window` too, and
  one is dispatched there when a window of the app has the focus again (at once) or none has it any more (60 ms after the browser moved
  it): the `lifecycle` shim.
- Device pixel ratio (`WindowRatio`, installed by `WindowsHost.run` before the page's view exists): the engine keeps one ratio for the whole
  page (it reads the opener's `window.devicePixelRatio` for every view, and hears a change through `matchMedia('(resolution: <n>dppx)')`
  on the opener), so a view cannot have its own. The page's ratio is that of **the window in use**: the opener or the pop-up last
  focused, pressed (`pointerdown`) or opened, each at its own screen's ratio, followed while the window is open (media query of that
  window, `resize`, and a read every 250 ms while a pop-up is open, since a browser may not say a change). When the window in use closes,
  the opener's ratio is back. With two windows on two screens at once, the one being used is sharp and the other is drawn at its ratio:
  blurry if its screen is denser, sharp but costlier if it is not. Layout and input are in CSS pixels and do not move or change on a
  switch. `window.devicePixelRatio` of the opener answers for the window in use. A `matchMedia` query written exactly
  `(resolution: <n>dppx)` (an optional space after the colon) is answered by `WindowRatio` for any code on the page, the engine's or an
  app's: it says `change` (a `MediaQueryListEvent` with `matches` and `media`) each time its own `matches` flips, both ways, and not
  when it does not; `addEventListener` (with `once`), `removeEventListener`, `onchange`, `addListener` and `removeListener` work. A
  query is held from its first listener to its last, so the engine's (it listens `once` and asks again after each change) is let go on
  each change and a query nobody listens to is never held: a page open for days collects none. Any other form of the question
  (`(resolution:2dppx)`, `(-webkit-device-pixel-ratio: 2)`, `min-resolution`, `max-resolution`, `dpi`) goes to the browser's own, which
  answers for the opener. Measured with the target's scale emulated through
  the protocol (2 and 1.25 for the pop-up, 1 for the opener): the canvas has one pixel per device pixel, and a tap, a drag and typing
  land in the right place in both windows. Not measured: a real second screen. Installed after the page's view exists
  (`WindowsHost.wrap` in multi-view mode) the engine's first subscription is the browser's own and the first change is not followed.
- A pop-up closed by the person, `handle.close()` and the opener's `pagehide` all end the window: `onClosed` runs once, the view
  is removed in the frame after its widget left the tree, and the opener's `pagehide` closes every pop-up.
- Wasm: windows, the pop-up view, the page's reasons and the first paint were run on `flutter build web --release --wasm` (Skwasm) in
  Chrome 159 on Windows: `popup_view.mjs` 34 of 34, `views_reason.mjs` 7 of 7, `first_paint.mjs` 6 of 6, the same as the JavaScript build then (Chrome and
  Edge 159: 34, 7 and 6). Nothing was found not to work. Windows and documents are compared as JavaScript objects (`===`, `sameObject`), so
  the comparison is the same in both builds. Serve `.mjs` as `text/javascript` (a Wasm build loads `main.dart.mjs` as a module), and, for
  Skwasm's threads, the cross-origin isolation headers; without them it runs single-threaded and warns. Not run on Wasm: Edge, Firefox.
- What was measured, and where: `tool/browser_test/MEASURED.md`, "The web".

## Also public

`AppWindowList` (a `ChangeNotifier` that keeps the list: `track`, `untrack`, `refuse`), `AppWindowsScope`, `InlineWindows`
(`reason: WindowRefusal.unavailable`), `ViewWindowBackend`, `ViewWindowFactory`, `ViewWindowSpec`, `WindowBlockedException`.
