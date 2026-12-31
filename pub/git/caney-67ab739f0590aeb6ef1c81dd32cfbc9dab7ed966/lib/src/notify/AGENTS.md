# Notices outside the window

## Notices when no window is looked at

`package:caney/notify.dart` (also in `caney.dart`): show a notice outside the window, and only while no window of the app is looked at. The web,
Windows, macOS and Linux have a way in this version; every other platform answers `NotifyLeave.unavailable`, `show` answers false and
`lastProblem` says why in a sentence.

```dart
enum NotifyLeave { given, notAsked, refused, unavailable }        // unavailable: this platform or page has no way
final class AppNotice {                                           // value equality
  const AppNotice({required String id, required String title, String? body, bool silent = false});
}                                                                 // the same id replaces the one shown
abstract interface class AppNotifier {
  factory AppNotifier({required String appName, String? appId, String? appIcon}); // this platform's; appIcon: Windows' alone
  ValueListenable<NotifyLeave> get leave;
  Future<NotifyLeave> ask();                                      // in the person's click
  Future<bool> show(AppNotice notice);                            // false: not shown, and `leave` or `lastProblem` says why
  void withdraw(String id);                                       // an id not shown is nothing
  Stream<String> get opened;                                      // the id chosen, once; the page is brought to the front first
  String? get lastProblem;                                        // why the last ask or show failed; null after one that did not
  void dispose();                                                 // withdraws what it shows
  static void forget({required String appName, String? appId});   // takes away what showing left on the machine (Windows, macOS)
}
final class NotifyWhenAway {
  NotifyWhenAway({required AppNotifier notifier, required ValueListenable<bool> attended});   // attended: AppWindows.attended
  Future<bool> show(AppNotice notice);   void dispose();                                      // dispose leaves the notifier alone
}
```

- **Nothing before the first use.** Creating an `AppNotifier` asks for nothing and registers nothing; no question, notice or permission
  watch exists until `ask`, `show`, or a listener on `leave`.
- **`ask` belongs in the click that starts the long job**, not at the app's start: Firefox and Safari take the question only inside a
  click, and a person asked with no reason says no. `ask` puts the question before it awaits anything, so call it from the handler.
  Asked outside a click, a browser leaves the answer `notAsked` (Chrome headless: at once; Firefox: no prompt). A question is put only
  while `leave` is `notAsked`; a `refused` answer is the person's, to change in the browser's settings.
- **`leave`** is read from the browser each time `value` is read, so it is right whoever changed it. Where the browser tells
  (`navigator.permissions`), listeners are told when the person changes it in the browser's settings while the page is open; the watch
  is registered by the first listener and let go with the last. Where the browser does not tell, `value` is still right when read.
- **Web.** The page's own `Notification`, no service worker, no push: `tag` is `<appId or appName>:<id>`, so one id replaces one notice,
  a click brings the page to the front (`window.focus()`, the opener's, whichever window asks) and closes the notice, then `opened` gives
  the id. A hidden or minimized page still shows a notice; **a closed page shows nothing**. A page in a frame, not on https or localhost,
  or in a browser with no `Notification` is `unavailable`, with the reason in `lastProblem`. A browser that has the object and refuses its
  constructor (Chrome on Android) makes `show` false with a `lastProblem`, never an exception. iPhone and iPad pages have it only when
  added to the home screen: not measured, so assume `unavailable`.
- **Windows.** A toast through the Windows Runtime over `dart:ffi` (`RoGetActivationFactory`, `HSTRING`), no plug-in, no native code
  and no Start menu shortcut. Its application id is `appId` (1 to 128 letters, digits, dots, dashes and underscores; an `ArgumentError`
  otherwise), else `caney.` and those characters of `appName`: it depends on the name alone, so it is the same across runs, updates and
  moves of the program, and so is the person's choice for it. The first `show` registers it: the key
  `HKEY_CURRENT_USER\Software\Classes\AppUserModelId\<id>` with `DisplayName` = `appName` and, given `appIcon`, `IconUri` = that path
  (each one an installer wrote stays, but an `IconUri` naming a file on a drive that is gone gives way: the program moved, or an update
  has another folder); Windows then
  keeps its own record of the id, with the person's choice, under
  `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\<id>`. Both stay when the app ends: **`forget`
  removes both and the id's toasts** (for an uninstaller; a notifier that shows again registers again). Reading `leave` and `ask` write
  nothing. The toast is `ToastGeneric` with the title and body as text, escaped whatever they hold (markup, and what XML 1.0 cannot hold
  as U+FFFD), and `<audio silent="true"/>` for `silent`; `Tag` is the id (a hash of it past 64 characters), `Group` is `caney`, so one id
  replaces one toast; `withdraw` and `dispose` remove it from the notification history (`RemoveGroupedTagWithId`).
  - **An id used before.** An app that had shown toasts under the id through another package, with a Start menu shortcut of that id, was moved
    to caney (Arm64, a debug build): Windows kept its setting for the id (Enabled; one switched off was not tried), the shortcut stayed as it
    was, the toasts came, and Windows' settings held one entry.
  - **A toast outlives the app.** One the app did not withdraw stays in the notification centre after the process ends, and nothing
    opens it then: no process hears its click, and caney registers no activator for the id to start one. So `dispose` the notifier
    before the app exits (its toasts go with it). A later run's `withdraw` takes away only what that run showed; its `show` of the same
    id replaces the toast, and `forget` takes every one of the id away.
  - `leave` is `ToastNotifier.Setting`, read each time: enabled, or no record yet (`ERROR_NOT_FOUND` before the first toast), is `given`;
    off for the app, off for every app, off by a policy and off by the manifest are `refused`, `lastProblem` naming which. `ask` puts no
    question and answers that. Windows tells no change, so listeners are told when an `ask` or a `show` finds one.
  - The click (`ToastNotification.Activated`) comes on a thread of Windows' and its delegate returns an HRESULT, so neither an
    `isolateLocal` callable (wrong thread) nor a `listener` (no return value) may be the delegate. The delegate is a COM object of Dart
    on the window's thread, an STA (the runner's `CoInitializeEx`), marshalled once into the MTA (`CoIncrementMTAUsage`, then
    `CoMarshalInterThreadInterfaceInStream` and, in a helper isolate, `CoGetInterfaceAndReleaseStream`); the toast is made, given that
    proxy and shown in a helper isolate, in the MTA. Whichever MTA thread calls the proxy, COM delivers the call through the window's
    message loop, so the delegate's Dart runs on the window's thread; its HRESULT goes back to the caller. A click restores the main
    window when it is minimized, brings it forward, takes the toast away and gives the id. A click that comes as `show` ends, before it
    has answered, is given when it has.
  - **What a person sees after the click**: the window lies over the other programs' windows, its title is drawn as inactive, its button
    in the taskbar flashes, and **it does not have the keyboard** until they click it. As a rule Windows refuses `SetForegroundWindow`
    there and leaves the keyboard with the window of its notices, also inside the click and to a COM activator (Windows Server 2025). So
    caney raises the window (`raiseAfterClick`, `lib/src/windows/win32_raise.dart`), for this click alone: not when the person has gone on
    to another program's window before the app heard the click (a minimized one is brought back all the same). A window the app keeps
    topmost, or that owns a topmost dialog, stays where it is, and its button flashes. Where Windows does give the foreground, the window
    has the keyboard too: it did so now and then for an app that heard the click seconds late, over the program the person had gone on to.
  - A click touches no window that is hidden, and none once the main window is closing, while the app settles what it still has to do at its end (a copied secret), or once the notifier is disposed.
  - The main window, which a click restores, is the one made by `WindowsHost.run(mainWindow:)`, else the view with the lowest id that
    has a window: view 0 under the stock runner; with a runner that makes no view, the first window the app made (the engine still names
    a view 0 to Dart then, with no window behind it).
  - `unavailable`, with the reason: no window of Flutter's yet (a test host, or `main()` before the first window), Dart on another
    thread than the window's (`GetWindowThreadProcessId`), a window thread in the MTA, or no toast class in Windows. Never an exception.
    The last three are kept for the process; "no window yet" and a COM call that failed while making the click's proxy are asked again
    at the next read, so a notifier made in `main()` is `given` once the window is there.
  - The delegate lives as long as the process; its address and its proxy's are in the process's environment variable
    `CANEY_TOAST_HANDLER`. After a hot restart the isolate that makes the next `AppNotifier` points it at its own code, so a click on a
    toast of the earlier isolate meets live code and gives no id. A click between a restart and that `AppNotifier` reaches the earlier
    isolate's code (a debug run only). A process the app starts inherits the variable, and Windows cannot keep one variable from a
    child, so the value begins with the process's id and creation time (an id is used again) and one that names another process is not
    read: the child makes its own delegate.
- **macOS.** `UNUserNotificationCenter` through caney's macOS plug-in (`CaneyPlugin`, channel `caney/notices`, `CaneyNotices.swift`).
  The app must be an application bundle with a bundle identifier: `UNUserNotificationCenter.current()` ends a process that has none (an
  Objective-C exception), so caney checks first and answers `unavailable` with the reason. For macOS to put the question the app must be
  signed (ad hoc is enough) and known to LaunchServices, which an app in a temporary folder (`/private/tmp`) is not: from there macOS says
  "Notifications are not allowed for this application", from the person's Applications folder it asked. Where it will not, `ask` is `unavailable` with macOS' words in `lastProblem`. A build without the plug-in (a unit test, a runner
  that did not register it) is `unavailable`, never an exception. `appName` and `appId` are not used: macOS knows the app by its bundle.
  - Making the notifier and registering the plug-in touch no centre; the first read of `leave`, `ask` or `show` does.
  - `leave` is `getNotificationSettings`: not determined `notAsked`; denied, or authorized with its alerts off or the alert style None,
    `refused` (`lastProblem` says which); authorized, provisional or ephemeral `given`. The centre tells nobody of a change, so it is read
    again at each `ask` and `show` and as the app becomes active, and listeners are told when the answer differs. **Until the first
    answer has come `leave` is `notAsked`** (the first read starts it): an app that then calls `ask` gets the truth, and no question is
    put to a person who was asked already.
  - `ask` calls `requestAuthorization` for alerts and sounds, and only while the person was not asked. `show` before that is false and
    says so in `lastProblem`; it puts no question. A refusal is `refused` also when macOS gives an error beside it: an error alone, with
    the person still not asked, is `unavailable`.
  - A notice is a request with no trigger whose identifier is `caney.notice:` and the id, so the same id replaces it and the app's own
    requests are never taken for caney's; `silent` has no sound, else the default one. Shows run one after another, and a `withdraw`
    while one is under way leaves nothing. `withdraw` removes the request pending and delivered; `dispose` withdraws what it showed.
    `forget` removes every request of caney's, pending or delivered, whichever run showed it; nothing more: the person's choice for the
    app is macOS' and stays.
  - **The delegate.** The centre has one delegate, which it holds weakly. At its first `show` caney's becomes it and keeps the one that
    was there: whatever is not caney's (presenting, a click, the settings button) goes to that one as before, and with none the app's
    other notices are not presented while it is active, as with no delegate. **An app that sets its own delegate after caney's first
    `show` replaces caney's**: `opened` then gives nothing, and the app's delegate decides how caney's notices are presented while the
    app is active. Such an app sets its delegate before the first `show`, and caney passes on to it what is not caney's.
  - A notice of caney's is presented while the app is active too (banner, list and sound): whether a window is looked at is
    `NotifyWhenAway`'s to decide, not the platform's.
  - **The click.** The centre calls its delegate on a thread of its own; caney goes to the main thread before it touches anything. The
    main window (the one made by `WindowsHost.run(mainWindow:)`, else the view with the lowest id that has a window: the stock runner's)
    is brought forward first (the app unhidden and activated, the window deminiaturized, made key and ordered front), then `opened`
    gives the id once; when there is no window to bring forward the id is still given. macOS brings the app forward for a click by
    itself, so the attention it causes may withdraw the notice (`NotifyWhenAway`) before the click is told: a click on a notice this
    notifier withdrew still gives its id, once. A dismissal is not a click. A click on a notice
    that an earlier run or an isolate before a hot restart showed gives nothing.
  - **A notice outlives the app** in the notification centre. A click on one that starts the app, or that comes before the first
    `show` of the run, is dropped: caney is not the centre's delegate yet. `dispose` the notifier before the app exits, or `forget`.
  - After a hot restart the plug-in's calls (`clicked`, the settings read as the app becomes active) reach the channel handler of the
    isolate running then, and none reaches the one that ended. Once the app terminates (`NSApplicationWillTerminateNotification`)
    nothing is sent to Dart.
- **Linux.** `org.freedesktop.Notifications` on the D-Bus session bus over `package:dbus` (`^0.8.1`, pure Dart; no plug-in).
  - Before the first `ask` or `show`, nothing opens on the bus; `leave` reads `given` when `DBUS_SESSION_BUS_ADDRESS` is set or
    `$XDG_RUNTIME_DIR/bus` exists, else `unavailable`. `ask` puts no question and checks `NameHasOwner` then `ListActivatableNames` for
    `org.freedesktop.Notifications`, answering `given` or `unavailable` with the reason in `lastProblem`.
  - `show` fetches `GetCapabilities` once per server owner and sends `Notify` with `app_name` = `appName`, `replaces_id` = the server's
    `uint32` id for an id already shown (else `0`), `app_icon` empty, `summary` = `title`, `body` escaped (`&`, `<`, `>`) when
    `GetCapabilities` includes `body-markup`, plain when it includes `body` without `body-markup`, and empty when it lacks `body` (or
    `body` is null), action `default` (`['default', '']`) when `GetCapabilities` includes `actions`, hints `desktop-entry` = `appId`
    when given and `suppress-sound` = `true` when `silent`, and `expire_timeout` `-1`. Shows run one after another; a `withdraw` or
    `dispose` while one is under way closes the notice when `Notify` returns and returns `false`.
  - Servers differ in which capabilities they report (`body`, `body-markup`, `actions`), whether `Notify` with `replaces_id` reuses the
    previous `uint32` id or allocates a new one, whether `ActivationToken` is emitted before `ActionInvoked`, and whether the daemon
    restarts; on `NameOwnerChanged` for `org.freedesktop.Notifications`, tracked server ids and cached capabilities are dropped.
  - `ActionInvoked` for an active notice brings the main window (the view chosen by `mainViewWindow`, matched against `FlView` inside
    `gtk_window_list_toplevels` over GTK 3 `dart:ffi`) forward with `gtk_window_present_with_time`, on X11 with the X server's own time
    (`gdk_x11_get_server_time`: with none GNOME leaves the window behind and says it "is ready") (calling
    `gdk_wayland_display_set_startup_notification_id` first when the symbol is present, the display is Wayland, and an
    `ActivationToken` arrived), then emits the id on `opened` once, then calls `CloseNotification` (with `noAutoStart`). If the
    window cannot be brought forward (Dart kept off GTK's thread by the runner is one case), the id is still given. `NotificationClosed` forgets the notice; signals for unknown, closed,
    replaced, or pre-restart ids are ignored.
  - `withdraw` and `dispose` send `CloseNotification` (with `noAutoStart`), on a new connection when a call that timed out dropped the
    one the notice was shown over, and `dispose` closes the D-Bus connection after any in-flight show and close finish. `forget` does nothing on Linux. Bus and method errors never throw (`show` returns `false` with
    `lastProblem`), and calls time out after 5 seconds. A server that refuses one notice, such as one of too many, leaves `leave` as it
    was. A null character in the words is sent as U+FFFD: a D-Bus string cannot hold it.
- **The words are the app's.** A lock screen shows them to whoever passes, so a title and a body hold no path, command or content nobody
  asked to show.
- **Replacing.** A browser may tell a notice closed when another with the same tag replaces it; that one is not the one shown now and
  forgets nothing of the new one. A click on a notice that was replaced does nothing.
- **`NotifyWhenAway`** shows only while `attended` is false, so a notice is shown for a page behind another tab or a minimized one, and
  never for one the person is in or for an undocked window that has the focus. When `attended` turns true it withdraws what it showed. An
  `attended` that turns true while `show` is still under way leaves nothing on the screen (`show` answers false and withdraws). After
  `dispose` it shows nothing and no listener is left. It listens to `attended` from its first `show`.
  On Windows a window left behind another program after a refused raise is unattended. A foreground file dialog of the app counts as attended.
- Not in it: push from a server, scheduled notices, buttons in a notice, a badge on the app's icon, sounds of the app's own.
  Android and iOS answer `unavailable` for now.
- What was measured, and where: `tool/browser_test/MEASURED.md`, "Notices when no window is looked at".
- What was measured, and where: `tool/desktop_test/MEASURED.md`, "Notices when no window is looked at".
