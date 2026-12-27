# One running app

`package:caney/one_app.dart` (also in `caney.dart`): whether this start of the app is the first, and a later start's words handed over to it.

```dart
abstract final class OneApp {
  static Future<OneAppAnswer> claim({required String app, String? key, List<String> args = const [], Duration patience = const Duration(seconds: 5)});
}
sealed class OneAppAnswer {}
final class OneAppFirst { Stream<SecondStart> get starts; Future<void> release(); }
final class OneAppHandedOver {}                   // end now, with exit(0)
final class OneAppNotAnswering { final OneAppTrouble why; final String? words; }
enum OneAppTrouble { hung, busy, otherRights, otherVersion, refused, tooLong }
final class OneAppUnguarded { final String why; } // nobody knows; the app decides
final class SecondStart { final List<String> args; final String folder; final String? token; Future<bool> take(); void refuse(String why); }
```

```dart
Future<void> main(List<String> args) async {
  final answer = await OneApp.claim(app: 'dev.example.app', key: configurationFolder, args: args);
  switch (answer) {
    case OneAppHandedOver():
      exit(0);
    case OneAppNotAnswering(:final why):
      return runApp(CannotStart(why));            // the app's own words; it opens nothing else
    case OneAppFirst(:final starts):
      WindowsHost.run(MyApp(starts: starts));
    case OneAppUnguarded(:final why):              // no place on this system: here the app says so to the person, and lets them go on
      WindowsHost.run(MyApp(unguarded: why));
  }
}

// In the state of a widget of MyApp's, where AppWindows.of(context) is there:
void didChangeDependencies() {
  super.didChangeDependencies();
  windows = AppWindows.of(context);
  listening ??= widget.starts?.listen((start) async {
    if (!await start.take()) return;              // it waits no more, and was told so
    open(start.args, from: start.folder);
    windows.main?.raise();
  });
}
```

- **Before anything that may be open once**, and before `runApp`: a start that is handed over shows no window.
- **The place is `app` and `key`** of one person in one session at a screen. `key` tells apart what may run side by side: give the configuration's folder, whole. The system frees the place as the process ends,
  in whatever way; nothing stale is left to clear. `claim` a second time in one process is a `StateError`; `release` gives the place up, such as before the app starts itself again.
- **Never two, never none, and nothing twice.** Of starts made together one is first. A first that goes before it took a start leaves the place to that start; one that is taking a start as `release` is
  called or the app ends finishes that, 2 seconds at most, so `quitApp()` straight after `take()` is right. One that is quitting (past the questions of
  its guards) takes none any more, and the later start waits until `MainWindow.lastWork` is
  done, and is first then; after a minute and its `patience` it is told `busy`. The place is free before the process is gone: open a file that only one may hold as if the one before could still be closing it.
- **`take()` at once**, before the work, and do the work only where it answers true: false is a start that waits no more, or that was answered already. Listen to `starts` once, as soon as the app's widgets
  are there and not before: what came meanwhile waits, and leaves `starts` if it is withdrawn. `refuse(why)` gives the later start words for its person (256 bytes).
- **How long a start waits**: `patience` for the first to say that it is there, which caney does by itself while the app's isolate runs: `hung` otherwise. One that began less than 30 seconds ago has until then, since it may be busy with its first window. Then 30 seconds for `take()`: `busy` otherwise, such as an app
  that is still starting, or never listens to `starts`. A start that is told either is withdrawn, and never done later. Once `take()` was called it is handed over, however busy the app is then.
- **What arrives is a wish, never a permission.** Any program of the same person can say it. Ask before you do what the person would be asked for anyway, and read `args` as an app reads its command line.
- **`args` and `folder` may be private.** caney puts them in no log, no error and no `toString`; do the same. They go from process to process over a pipe or a socket of this person alone, and are written to no
  file. 256 arguments and 64 KB in all, no zero byte: more is `tooLong`. A path that is not whole is of `folder`.
- **The window in front**: after `take`, `MainWindowHandle.raise` has the later start's right to come to the front (Windows) or its token (Wayland), and still answers whether it did.
- **`otherRights`**: the first runs as administrator and this one does not, or the other way round; or the place is another person's, on Linux and macOS also where the app runs as `root` in the person's folder. What such a
  start leaves there is cleared by the next one, unless it may not be read. **`otherVersion`**: caney's own words between the two changed. For both the person ends the running
  app first; say so.
- No list of the running starts, no files' contents, no second instance's window: this is a start's words and an answer. For more between two that run: `lib/src/link/AGENTS.md`.

## By system

| | |
| --- | --- |
| Windows | A named pipe whose first instance is the place. It is open to this person's SID and to programs with no fewer rights than its maker (its integrity level); a start speaks only to a pipe that this person owns and that has no fewer rights than itself. Two sessions of one person have a place each |
| Linux | A locked file and a socket, `caney-` and 16 letters, in `$XDG_RUNTIME_DIR`: one for all screens of the person. An app that wants one on each puts the display in `key`. No such folder, or one others may open: `OneAppUnguarded` |
| macOS | The same in the person's temporary folder (`$TMPDIR`; without it `OneAppUnguarded`). A socket's path has room for 103 bytes, so for a folder of 80: in an app's sandbox the person's short name and the app's id may have 44 letters together, and it is `OneAppUnguarded` past that. macOS itself starts an app from the Finder once, and tells the app of files and links by an event, which caney does not give |
| A page, a phone | `OneAppUnguarded` |

Systems clear old files out of those folders (macOS after 3 days, Linux after 6 hours at the soonest), so the first gives both new times once an hour. If they go all the same, as they may
where a computer slept for days, the first goes on and hears of no start any more, and the next start is first too, beside it: an app that must never be there twice also locks what it opens.

## Tests

```dart
final system = TestOneApp();                      // claim says first; TestOneApp(answer: ...) for another answer
addTearDown(system.dispose);
final answer = await system.start(['--open', 'x'], folder: '/home/me');   // what the later start gets
```

Without it a claim in `flutter test` is `OneAppUnguarded`. What was run where: `tool/desktop_test/MEASURED.md`, "One running app".
