# The open, folder and save dialogs on Windows

What `pickFiles`, `pickFolder`, `pickNewFile` and `saveFile` do on Windows; their signatures and answers are in [AGENTS.md](AGENTS.md). They show Windows' own `IFileOpenDialog` and
`IFileSaveDialog` through `dart:ffi`: no plug-in and no native code, so they work in an app whose runner makes no window (`file_selector`'s Windows plug-in ends such an
app). macOS and Linux use `file_selector`.

## One per window

- The dialog belongs to the window of the `context` that asked, and holds back that window alone. Each dialog runs on a thread of its own, so Dart goes on, and the
  app's windows draw and answer while it is open.
- A window has one dialog at a time, of any of the four: a second ask is refused at once. Windows have one each, answered in any order.
  `pickExistingOrNewFile` asks nothing in a window that has one: it is `NewFileRefused` at once.
- `PickCancelled`, `FolderCancelled`, `NewFileCancelled` or `SaveCancelled`: the person closed it, or its window or the app went, or the main window was hidden. A window that goes takes its
  dialog off the screen first, whoever destroys it: the person, caney, a plug-in. Nothing else of the app is touched by that.
- **An app's end cancels its dialogs only once nobody has refused it**: an exit that is refused (a `CloseGuard`, an `AppLifecycleListener`) leaves them open. One
  asked for while the app is ending by `quitApp` or its main window's closing is refused.
- **A hidden window has no dialog on the screen.** Hiding the main window (`MainWindowHandle.hide`, its closing with `MainClosing.hides`, or the person's minimise with `minimizeHides`) cancels the dialog over it,
  also where the window is only minimised for that, and one asked for while it is hidden is refused: also before a window that starts with `startShown: false` has been
  on the screen. Minimising is not hiding: the dialog leaves the screen with the window and comes back with it, as Windows does.
- `PickRefused`, `FolderRefused`, `NewFileRefused` or `SaveRefused` otherwise: no window to ask over (the `context` is no longer mounted, or its view has no window: in an app whose
  runner makes none, the engine's implicit view), the window is hidden, or Windows gave no dialog or no path; `debugPrint` says which (`caney: no file dialog (…)`).

## A dialog that answers nothing

A dialog's thread can be held by the system: a share that is gone, an add-on to the shell.

- It is not waited for more than 3 seconds as its window goes: the window goes, the app goes on, and the dialog stays on the screen until its thread goes on, then
  answers cancelled.
- **A dialog still opening pays this wait too**, as may any on a busy computer: closing its window just after the click that asked for it can stop the app for up to
  3 seconds. A dialog that has answered is not waited for.
- **An app that ends with such a dialog is ended by caney**, however it ends (`quitApp`, `exitApplication`, a window's closing), with windows left or none: Flutter's
  engine does not finish ending while a dialog's thread is held. caney looks as the engine says it ends, which is after the engine has destroyed its windows and so
  after each `onClosed`, and after what caney does as an app ends (`lastWork`, the windows' places, a copied secret, the tray icon). Each dialog open then is asked
  to close again and waited for up to 3 seconds more.
- **So each window's dialog has about 6 seconds to close** (3 as its window goes, 3 as the engine ends), and they are waited for one after the other. One that
  closes within that ends nothing. One that takes longer is taken for held though it is only slow: the process is ended under it with `TerminateProcess`, with
  `dart:io`'s `exitCode`, and `debugPrint` says so. Nothing that would have run later runs: no library's clean-up, and an exit code given to `exitApplication` is
  lost. `exit` of `dart:io` needs none of this.
- **Native plug-ins that the engine would tell of its end after caney are not told in this one case**, so what they would do then is not done. Flutter's engine calls
  what was registered for its end in the order of the functions' addresses, not of registration, so caney cannot ask to be last, and it ends the process as its turn
  comes, since the engine does not finish while the thread is held. It was seen to be called before the plug-ins, so count on none of them. Where no dialog is held,
  caney changes nothing of the engine's end.
- **Two engines in one process**: the end of one that has such a dialog ends the whole process.
- **Not in a debug build**: the engine cannot be told to forget what it was asked to call, and after a hot restart it would call code that is gone, so a debug build does
  not ask. There such an app stays running until the tool that runs it stops it. So does one where Dart runs on a thread of its own, which the engine cannot call
  (`debugPrint` says so once).

## What comes back

- Paths come whole: longer than 260 characters too (with no `\\?\` mark and no short `NAME~1` parts), with names outside ASCII, and of a network share by its
  `\\host\share` address.
- An open dialog names files that are there; `accept` filters by extension. A save dialog asks before it writes over a file, gives a name typed without an extension
  that of `name`, and offers that extension or all files; with a `name` that has no extension there is no filter and none is added. The app's current directory is not
  changed.
- **The suggested name may be changed.** Windows reads `%NAME%` in the dialog's box as a variable and takes no `< > " | ? *` in a name, so each of these characters is
  suggested as `_`. A `name` of more than 255 characters is cut to that, in front of an extension of 12 characters at most (a longer end is cut with the rest),
  and what is cut ends in no dot or space.
- A folder dialog is the open dialog choosing folders (`FOS_PICKFOLDERS`), of the file system alone: a library or a phone, which have no path, is not chosen.

## Tests

- Under `flutter test` (`FLUTTER_TEST` set) the dialogs are `file_selector`'s, so a test's own `FileSelectorPlatform` answers. In an app run by
  `flutter test integration_test` they are caney's.
- What was run, and what was not: `tool/desktop_test/MEASURED.md`, "Open, folder and save dialogs on Windows".
