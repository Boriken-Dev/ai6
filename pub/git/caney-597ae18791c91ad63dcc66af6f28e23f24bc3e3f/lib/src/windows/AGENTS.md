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
    WindowPlace? place,              // where it opens: see "Size and place"
    Map<String, String> args = const {},    // written to the store with `rememberOpen`: no place for a secret
    WindowPlacement placement = WindowPlacement.auto,
    VoidCallback? onClosed,          // once, whoever closed the window; the window is no longer in `windows`; an error it throws is reported
  });
}

final class WindowPlace {                    // a point in the work area of a display, for a window's top left corner
  const WindowPlace(Offset at, {Display? display});  // at: logical pixels from the work area's top left; display: see "Size and place"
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
  bool setPlace(WindowPlace place);                  // false where the system has no way: see "Size and place"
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
  WindowPlaces(LayoutStore store, {bool rememberOpen = false, void Function(Object error, StackTrace stack)? onError});
  Future<void> load();                               // to wait for before run, with a store that is not a SyncLayoutStore
  bool get rememberOpen; set rememberOpen(bool value);   // this and the next three: see "The windows of last time"
  List<LastWindow> get lastOpen;
  List<LastWindow> openAgain(AppWindows windows, WindowRequest? Function(LastWindow window) request);   // those refused
  void forgetLastOpen();
}

final class LastWindow {                             // a window that was open as the app last ran; made by WindowPlaces
  String get kind; String get title; Map<String, String> get args; WindowPlacement get placement;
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
- On a desktop a window is in `windows` while the system is still making it. Windows runs the engine's tasks meanwhile (frames,
  timers, answers from the system), so `open` may give back a window that is closed already (`isClosed`): look before the handle
  is kept. Asked for while a frame is drawn, or in an app's first build, it is made right after; one that then fails is closed
  (`onClosed` runs) and reported.
- Windows runs them at every change of a native window's size too, so `setSize`, `setPlace`, `activate` and `WindowFullscreen.request`
  asked for in a frame or a first build are done right after it, and `size` says the old one until then.
- An app's tests get those frames from `TestWindowOpening({VoidCallback? onOpening})` (`package:caney/testing.dart`; `count`,
  `dispose`): a window made while it is in place draws one as it is made and at each change of its size, full screen and
  `activate` among them; what `onOpening` throws, the creation throws.
- Under `flutter test` with windowing on, `WindowsHost.wrap` opens the test's own windows on macOS as on Windows and Linux, though
  the app itself opens none beside the stock runner's view there.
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
- On X11 two windows run, drawing with OpenGL: seen under Xwayland in a headless sway. Not tried: an X server with a graphics card. A Flutter older than
  3.52 ends the app there as the second window opens (`BadAccess` from GLX). With `FLUTTER_LINUX_RENDERER=software` a release runner needs Impeller off, as
  `tool/desktop_test/app/linux/runner/my_application.cc` does.
- **On Linux with the runner's main window (`wrap`), the first press in a second window may lose the focus it gave**: Flutter's engine watches the runner's window alone and calls the app
  inactive as that one is left, so Flutter takes the focus out of what was pressed. A second press gives it back. Not with a main window made in Dart (`run(mainWindow:)`): take that one
  for an app of several windows.
- `wrap` and `run` also answer every drag of files over the page and over each browser window of the app, with or without a `FileDropArea` there: see `lib/src/files/AGENTS.md`.
- Closing the main window of a `wrap`ped app is the platform's business; closing any other closes only that window.
- **`AppWindows.attended` on a desktop** follows Flutter's lifecycle (`resumed`). On Windows, the process that owns the foreground
  window decides once Windows names one. A file dialog of the process counts as the app. A moment with no foreground window keeps
  the last ownership answer. A locked session or an app with every window hidden or minimized is unattended. Each read checks Windows, and while
  listened to with a window shown, the foreground and session lock are checked every 2 seconds. The lock comes from
  `WTSQuerySessionInformationW(WTSSessionInfoEx)` and a failed lock query says unlocked.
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
- After the host or `AppWindows` is disposed, what is not written is written, once more if that fails, and nothing after, nor over what another wrote since.
- A mounted `WindowsHost.wrap` keeps its `places`: given others it goes on with the first and reports an `AssertionError` in debug. Use a new key for others.
- Nothing is remembered without a `WindowPlaces`, and it writes to its store alone. Give it a store of its own, not `ShellLayout`'s: each keeps one text.
  `LayoutStore`, `SyncLayoutStore`, `MemoryLayoutStore` and `fileLayoutStore` are in `windows.dart` too.
- The main window made in Dart has a place of its own, and opened windows have one for each `WindowRequest.kind`: windows to be told apart (one a computer, say) need kinds of their own.
  64 kinds are kept, the ones used last. While one of a kind is open, another of it opens in the size alone. A tab has none, and the main window of a stock runner (`wrap`, or `run` with no
  `mainWindow`) is the runner's.
- The size asked for stands until the window is changed, so an app may ask for another in a later version. A change is written half a second after the last one, and as the window closes;
  the app does not end by its main window's closing or `Cmd+Q` before it is written (2 seconds at most). A window that is maximised keeps the size and place it goes back to; one that is
  minimised or full screen keeps what it had, and opens plain; a hidden one on X11, which tells no frame of it, keeps its place. One whose first frame has not come 10 seconds after it opened stays plain and is written
  as that; what its kind keeps stays.
- A kind is kept field by field: a window only moved changes the kind's place and leaves the size that was kept, one only sized changes the size and leaves
  the place, also where the window's own differ, as one opened again does.
- **A window asked for in a place**: `WindowRequest.place` as it opens, `AppWindowHandle.setPlace` later, with `WindowPlaces` or
  without. `at` is measured from the top left of the display's work area, in that display's logical pixels, to the window's top left
  corner, its title bar with it, so the same `WindowPlace` is the same spot at any scale. With no `display`, a new window goes to the one
  of the app's window in use (the one with the keyboard, else the main one), and a window that is there stays on its own. Name one with
  `View.of(context).display`, or another of `PlatformDispatcher.instance.displays`. One that is gone since counts as none named, on X11
  however many of the same size and scale there are.
- **Which wins**: the place asked for, then the one kept, then the system's. A window opened in a place asked for is not maximised; that
  it was stays kept. The size kept for its kind still holds. `setPlace` is a change like any other: the place is kept.
- `setPlace` answers whether the system has a way, not whether the window has arrived: asked in a frame it is true before the window has
  moved, and a window manager or a browser may put it elsewhere. False: no way here (Wayland, a tab), or the window is closed, minimised
  or full screen. A maximised window is restored first. On Windows a move alone draws no frame inside the call; a restore, and a move to a
  display of another scale, change the size and do, so every `setPlace` asked in a frame waits for its end.
- On Windows the frame has a border at the sides and the bottom that is not drawn: at `Offset.zero` the drawn edge is a few pixels in.
- A window opens where it was while its top can be taken hold of on some display. Otherwise (a display taken away, a title bar out of reach) it is moved whole into the work area of the nearest one, no
  larger than that; what was kept stays, so it is back in its place when the display is. The size is in logical pixels, whatever the scale of the display.
  macOS also brings a window that hangs over the bottom of the work area up into it as it shows it; what was kept stays. On X11 the title bar is the window
  manager's and known only once the window is on the screen: the bringing in of one as it opens does not count it, so where the window manager does not hold windows to
  the screen (openbox does) it may end over the bottom by that height. `setPlace` counts it.
  On macOS a window that fills the work area counts as maximised: it is kept so, and `setPlace` restores it first.
- A store that fails is told to `onError` and nothing is thrown; a text that could not be read is asked for again before anything is written over it, and one that is no such text counts as none.

| Kept, and asked for | Size | Maximised | Place kept | A place asked for |
| --- | --- | --- | --- | --- |
| Windows | yes | yes, once the first frame is shown | yes | yes |
| Linux, X11 | yes | yes | yes | yes; the window manager may move it |
| Linux, Wayland | yes | yes (not run) | no: Wayland tells no program where its windows are | no: `setPlace` is false |
| macOS | yes | yes, zoomed | yes | yes |
| A browser's pop-up | yes | no: a page is not told | no | yes, `left` and `top` of `window.open` and `moveTo`: below |
| A browser's tab | no | no | no | no: `setPlace` is false |

In a browser a place is measured in the available part of the screen of the window that asks (`setPlace`: of the pop-up's own), and
`display` is left out: a page is told of one screen. A browser keeps a pop-up on the screen it is on, whole, whatever is asked, unless the
person has granted the site window management; a browser may also offset or ignore it, and a phone's has no pop-ups to place. None of
that is an error: the window opens, and `setPlace` has answered true.

- On Windows and macOS Flutter tells an app of a size and of the focus, not of a move: a move by the person alone is kept with the next of those, or as the window closes, and an app that is killed loses it. One by `setPlace` is kept.
- What was run and what was not: `tool/desktop_test/MEASURED.md` and `tool/browser_test/MEASURED.md`, "Size and place".

### The windows of last time

```dart
final places = WindowPlaces(fileLayoutStore('$folder/windows.json'), rememberOpen: true);
// In the main window, once, with `AppWindows.of(context)`:
places.openAgain(windows, (last) => switch (last.kind) {
  'run' => runWindow(last.args['id']!, placement: last.placement),   // the app's own WindowRequest
  _ => null,                                                         // a kind it has no window for any more: dropped
});
```

- With `rememberOpen`, each window `AppWindows.open` opened is written to the store while it is open: its kind, its title, its `args`,
  whether it is a tab, its size, its place where the system tells it, and whether it is maximised. **Nothing else of it, and never its
  content; `args` and the title are written as they are, so no password, token or secret belongs in them.** The main window is not one.
  `rememberOpen` may be set at any time. Off: `lastOpen` is empty and the store forgets the open windows at once (a failed write is made again with the next, or
  at the app's end); sizes and places stay. On: those open then are written. A store read without it is forgotten: make the places with the person's setting.
- A window that the person or `close` closed is not opened again. One that went with the app is: the app's end (`quitApp`, `Cmd+Q`, the main
  window's closing that ends it), `AppWindows.dispose`, a page left or loaded again, and an app that was killed, since a window is written
  as it opens. A window the app closes itself once it is ending (in its `lastWork`) stays too.
- `openAgain` opens each in the size and place it had and maximised if it was, whatever its kind's other windows are kept at, which stays
  as it was until the window is changed; a `WindowRequest.place` of the answer wins over the place. It takes no `placement` from the last window: give
  `last.placement` to the request for a tab to be a tab again.
- A window stays in `lastOpen`, in this run and the next, until `openAgain` opens it, its function answers null, `forgetLastOpen` is called,
  or the app itself opens one of the same kind and `args`, while the store is still being read too and closed again or not. The newest 32 are kept.
- One opened again that nobody moves or sizes stays written with the size and place it had, whatever of them the displays there are could show.
  Those open or asked for as their host goes are in `lastOpen` for the next host of the same `WindowPlaces`, mounted before that or after.
- A browser opens a window only for a click, and as a rule one window a click: show `lastOpen` with a button and call `openAgain` from it.
  What it returns was refused (`lastRefusal` `blocked`), stays in `lastOpen`, and opens at the next click. `lastRefusal` is that of the last one
  `openAgain` tried: null where that one opened, whatever was refused before. A browser is not told a window's
  place. A pop-up closed just as the person leaves the page, or within half a second before, may be offered again.
- On Windows and macOS an app is not told that a window was moved: one the person moved and nothing else is, after a kill, where it was at its last change of size or focus.

### The page's address

```dart
PlatformRouteInformationProvider pageRouteInformationProvider();   // for MaterialApp.router or a RouterConfig; dispose it with the app
// package:caney/testing.dart, not in caney.dart: the same provider over an address a test keeps (null: the route in memory alone)
PlatformRouteInformationProvider addressRouteInformationProvider(PageAddress? address);
final class TestPageAddress implements PageAddress { TestPageAddress([String route = '/', Object? state]); }   // a history in memory: ../shell/ADDRESS.md, "In a test"
abstract interface class PageAddress {
  String get route; Object? get state;                 // the entry shown: its route, `/` for none, and its history.state
  void push(Object? state, String route); void replace(Object? state, String route);
  void go(int steps, {String? key});                   // back where negative; to the entry of `key` where the browser has
                                                       // the Navigation API; `listen` tells of it
  List<String>? get keys;                              // that API's keys up to the entry shown, it last; null without it
  int get length;                                      // how many entries the history holds (history.length)
  VoidCallback listen(VoidCallback popped);            // another entry is shown: back, forward, an address typed; returns the stop
}
```

- `pageRouteInformationProvider()` is called after `WidgetsFlutterBinding.ensureInitialized()`, else a `StateError` says so.
- An address that follows what is on the screen, and pages with an address each: `ScreenAddress` and `PageStack`, `../shell/ADDRESS.md`.

- In a browser page whose windows are views (`caneyStart`) the engine has no implicit view and keeps no address: this provider keeps it
  through the page's URL strategy (hash by default, the app's `usePathUrlStrategy()` or its own; a `<base href>` prefix works with the
  path strategy). Everywhere else (a desktop, a phone, a page of one view) it is Flutter's own `PlatformRouteInformationProvider` at
  `defaultRouteName`, so an app writes no platform test. In a page of one view it starts with the router's state the entry holds, which Flutter's
  own gives on back and forward alone.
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
  - `monospace: true`: the page's `monospace` face, from the files `dart run caney:fonts` puts into `web/`
    ([FONTS.md](../../../tool/web/FONTS.md)); another value than true or false is an `Error`.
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
  while one is looked at. The tab in front holds a shared Web Lock (`caney:attended:<base path>`), which the browser takes back however the tab ends; a page that is not secure has no locks and counts itself alone.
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
