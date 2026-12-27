# An app that lives on with no window

For an app that serves something, or waits for something, while no window of it is open. With `package:caney/windows.dart` (also in `caney.dart`); its icon in the tray
is `lib/src/tray/AGENTS.md`.

```dart
enum MainClosing { quits, hides }                 // what the person's closing of the main window does

class MainWindow {
  const MainWindow({required Size size, required String title,
    bool startShown = true,                       // false: this start shows no window, not for a moment
    MainClosing closing = MainClosing.quits,
    Future<void> Function()? lastWork,            // done once, at every quitting, before the app exits
    VoidCallback? onClosed});                     // not with hides (an assertion)
}

abstract interface class MainWindowHandle {       // AppWindows.of(context).main
  ValueListenable<bool> get shown;                // false while it is nowhere; a minimised window is shown
  void show();
  void hide();                                    // minimised where there is no tray icon; nothing in it ends
  void minimize();
  Future<bool> raise({String? token});            // shown, in front, with the keyboard; false: the system kept it behind
}

Future<bool> quitApp();                           // false: a question was answered no, and the app goes on
```

```dart
void main(List<String> args) => WindowsHost.run(
  const MyApp(),
  mainWindow: MainWindow(
    size: const Size(1100, 760),
    title: 'My app',
    startShown: !args.contains('--background'),
    closing: MainClosing.hides,
    lastWork: () => myServer.stop(),
  ),
);
```

- **The app makes its main window in Dart**: `WindowsHost.run(mainWindow:)`, on a runner that starts the engine alone (`dart run caney runner`, `tool/new_app/AGENTS.md`; Linux
  needs no change). With a stock runner's window, on a page and on a phone `main` is null, and closing is the system's. It is null too once the window is closed and the app goes on (`onClosed`).
- **Hidden only with a tray icon.** `hide`, and closing with `hides`, minimise the window while the app has no icon that the person can see (`AppTray`), so that it is never lost. A
  window that is away follows the icon: minimised as the icon goes for more than 2 seconds, hidden again as it comes back, unless the person took it back meanwhile. One that
  started with `startShown: false` waits 10 seconds for an icon, on no screen, also where there is certainly none yet; then it is minimised, and hidden as an icon comes later.
- **So such an app needs its own Quit, in the window too.** With `hides` no closing of a window ends it: where there is no tray, its menu is not there either. Call `quitApp` from a button
  or a menu of the window. What the system has of its own still ends it: Cmd+Q and the Dock's Quit on macOS, signing out.
- **Hiding ends nothing**: no `CloseGuard` is asked, `lastWork` is not done, and what the window drew stays as it was. An app that must lock itself then listens to `shown`.
- **`raise` looks afterwards** whether the window has the keyboard, for half a second (a second and a half on Linux where it was never on the screen), and answers that. After a click on
  the tray icon Windows allows it, and another system may. After one on a notice of caney's Windows as a rule does not: caney puts the window over the others then, without the keyboard. Without a click Windows lights the window's button in the taskbar instead, and a Wayland compositor marks it: tell the person with a
  notice where the answer is false. [token] is Wayland's activation token; one that came with a click on the tray icon is taken by itself.
- **A window kept as maximised** that starts with `startShown: false` is maximised once it is really on the screen, not while it is minimised.
- **`lastWork` is done once, however the app is quit**: `quitApp()`, Cmd+Q, the Dock's Quit, the menu's, the closing of a main window that ends the app, `exitApplication(AppExitType.cancelable)`.
  Whichever comes first begins it, and the others join. In order: every `CloseGuard` is asked (a hidden window with a question is raised first, and is shown for it even where it cannot be
  raised), then every `AppLifecycleListener.onExitRequested`; `lastWork` runs for as long as it needs; window places are written (2 seconds at most); a copied secret is cleared (1 second); the tray icon goes, and a later start that is just being taken is told so (3 seconds at most); the app exits.
  - **One Quit asks each once, and a refusal by any of them holds**: nothing was done, the app goes on, and `quitApp` answers false. So it does where a question is open already. A call while one
    is under way gets its answer. An `onExitRequested` answers, and does not call `quitApp` itself: that is the same Quit, and its refusal would keep the app.
  - **What the person sees**: the windows stay as they are and take no input (the pointer, the keys, a screen reader's actions), so that nobody uses an app that is half ended, and go
    together at the end. A window that was hidden stays hidden. In the tray's menu every line but the Quit is off then (`lib/src/tray/AGENTS.md`), and a click on the
    icon still opens. They are still drawn: an app whose work takes seconds shows that itself, from inside `lastWork`. A press that is held as it begins comes to nothing. Files dropped on a window
    and a paste of the system's own still reach the app. Nobody is asked any more, and another window that the person closes stays until the app goes.
  - **One that fails** is reported, and the app ends. **One that never ends** does not keep the app: a Quit of any kind, the closing of the main window with `hides` too, ends the app without the rest
    once the work has run for 5 seconds, and asks nothing. Before that it changes nothing: it is taken for the first one pressed twice, or a key held down.
  - **As the person signs out or the computer goes off it begins too, and may be cut off**: nobody is asked, a question that is open is not waited for, and the system gives a few seconds
    at most. **On Windows a tray icon holds it up for 3.5 seconds**; without one the system does not wait for the app. Do what matters most first, before the first `await`. Windows says so to the main window (`WM_ENDSESSION`), which has to be there; on Linux it is SIGTERM, which a desktop that takes its display
    away first does not send in time. macOS asks as for Cmd+Q, and is answered no by every Flutter app before it ends: a log out may have to be asked for again.
  - `exitApplication(AppExitType.required)`, `exit` and a kill do not run it. A main window that closes with `onClosed` does not end the app: it runs at the quitting after that.
  - **On Linux `exitApplication(AppExitType.cancelable)` works once in the life of an app**: Flutter's engine throws at every one after a refused one. Call `quitApp`, which works always.
  - A stock runner's window has no `lastWork`. There `quitApp` asks and exits.
  - **On a phone `quitApp` answers false before anything is done**: the system ends an app there. The same on a page.
- `AppWindows.attended` is false while no window of the app is on the screen. The system's own word would not do: Flutter's lifecycle stays `resumed` on Windows with every window hidden.
- A click on a notice of caney's raises the main window, hidden or not.
- A window that is hidden goes on drawing as Flutter asks it to. An app with something that moves all the time stops it while `shown` is false.

## By system

| | |
| --- | --- |
| Windows | Every closing of the main window does what `closing` or `onClosed` says, also where it is the only window of the process: Flutter's engine makes that one a request to end the app, and caney takes it first. A plug-in of the runner's hears no `WM_CLOSE` of that window |
| Linux | Run in sway, over Wayland and X11. sway has no minimised windows: the window just stays there. A window of X11 comes back where it was, one of Wayland where the compositor puts it |
| macOS | Run on macOS 15.7, everything here but a second display and a Mac that sleeps. A window that starts hidden was at no time to be seen. A SIGTERM ends the app at once, with nothing asked and no `lastWork`: a log out does not send it. A press on the Dock's icon shows a hidden window: the app's delegate says so (`applicationShouldHandleReopen` in `tool/new_app/AppDelegate.swift`, which `caney runner` puts there); a delegate of your own needs the same method |

What was run where: `tool/desktop_test/MEASURED.md`, "An app that lives on with no window".
