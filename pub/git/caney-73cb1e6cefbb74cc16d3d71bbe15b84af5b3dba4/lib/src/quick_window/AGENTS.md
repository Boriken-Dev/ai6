# A quick window

`package:caney/quick_window.dart` (also in `caney.dart`): a small window over the others for a moment, with the keyboard, to look something up or write a line down and go on. Opened by a key that
works in every program (`lib/src/anywhere_keys/AGENTS.md`), a line of the tray's menu, or a later start of the app.

```dart
final class QuickWindow {
  QuickWindow({required AppWindows windows, required String title, required Size size, required WidgetBuilder builder, bool keeps = false});
  Future<QuickOpening> open();
  Future<void> close();
  Future<void> toggle();                          // for a key: closes one that is open with the keyboard, else opens it
  ValueListenable<bool> get isOpen;
  void setSize(Size size);                        // open or not; asked in a frame, done right after it
  Future<void> dispose();
}
enum QuickOpening { open, behind, locked, notHere }
```

```dart
late final quick = QuickWindow(
  windows: AppWindows.of(context),
  title: 'Find in Notes',
  size: const Size(640, 56),
  builder: (context) => MyTheme(child: FindLine(
    onRows: (rows) => quick.setSize(Size(640, 56 + 44.0 * rows)),
    onChosen: (note) async {
      await quick.close();                         // the program before has the keyboard again
      open(note);
    },
  )),
);
AnywhereKeys.follow(table, {'find': quick.toggle});
```

- **It goes** on Escape, as it loses the keyboard (a click elsewhere, another window), as the session is locked or the computer sleeps, and by `close`. Escape is heard after the widgets inside: one that
  handles it, such as an open menu, a dialog or a text field's toolbar, has it to itself. A text field below a `MaterialApp` of the contents does not keep it; nor do its suggestions (`Autocomplete`) or its menu (`DropdownMenu`) while they are closed. Text that is only selectable keeps it (`SelectionArea`), and so do contents with an `ActionDispatcher` of their own. A file chooser or another window opened from it takes the keyboard, and it goes.
- **Whoever had the keyboard has it again** after `close`, Escape and `toggle`, asked for in the same turn before `isOpen` listeners run, and settled once `close` completes on Windows. After a click elsewhere it stays there.
- **Built anew each time**: as it closes its contents leave the tree, so nothing that was typed stays, and the next opening shows nothing of the last. With `keeps: true` it comes back as it was, its
  animations at rest meanwhile.
- When the window gets the keyboard, its contents keep their focus choice. A field with `autofocus: true` can take focus once it is laid out, whether it is bare, inside an app of its own, or on a page that arrives later. A kept window can return focus to its last field.
- **On the screen the pointer is on**, in the middle and a fifth down. `setSize` keeps its top edge and its middle, so it grows downwards; larger than the screen it is made smaller. The person cannot move or
  resize it, and nothing keeps its place. There is no size by the contents: say it.
- **One is open at a time** in an app: opening another closes it.
- **`behind`**: it is there and the system kept the keyboard where it was. It stays until the person clicks it, or the key raises it. **`locked`** (Windows): nothing was opened. **`notHere`**: a page, a phone,
  an app built without Flutter's windows, one that is ending; show the same in the app's own window there.
- **It is no window of the app's lists**: not in `AppWindows.windows` and not told to `closed`; in an app with no window on the screen `AppWindows.attended` stays false while it is open. It is **no way back to the app**: an app with
  no other window still needs its tray icon (`lib/src/windows/LIFE.md`), and its Quit is not in here. Nothing asks a `CloseGuard` in it.
- **Not as the app starts**: a main window that is still coming takes the keyboard from it, and it goes at once (seen on Wayland; `open` answers `behind` then too, and `isOpen` is false). Open it once the main window is there.
- It draws below none of the app's own widgets, as every window (`lib/src/windows/AGENTS.md`): bring the theme, the direction and the words in `builder`, and fill it with a colour.
- The first opening makes the window, and it is kept, hidden, for the next; `dispose` takes it away. It goes with an app that ends.
- **On Windows beside a stock runner's window** (`WindowsHost.run` without `mainWindow`, `WindowsHost.wrap`) it is made anew each time, since a hidden one would keep the runner's window from being the last,
  whose `CloseGuard` is asked (`lib/src/windows/AGENTS.md`). `keeps` keeps nothing there: hold in the app what is to stay. Seen: no window of it is left after it closed. That the guard is asked then
  was judged by reading Flutter's engine only.

## By system

| | |
| --- | --- |
| Windows | Over the others, in neither the taskbar nor Alt+Tab, with round corners on Windows 11 |
| Linux, X11 | Over the others and in no list, as far as the window manager follows the hints. Not tried under a window manager of X11 |
| Linux, Wayland | **No program may choose where its window is, put it over the others, or leave it out of the lists.** It is a window without a border that nobody can resize, where the desktop puts it (most: the middle of the screen in use; sway lets it float), and it still goes as it loses the keyboard. It gets the keyboard by the token of the key, of a click in the tray or of a later start; opened from a timer it may be `behind` |
| macOS | Over the others, and the program before is active again. Run on macOS 15.7. Meant to be over a program in full screen too, in no list, and to go at a lock or a sleep: not tried |

## Tests

In `flutter test` with windowing on it opens in the test's own windows and always gets the keyboard; pump while it opens and closes. Without windowing it is `notHere`.

```dart
final opened = quick.open();
await tester.pump();
await tester.pump();
expect(await opened, QuickOpening.open);
await tester.sendKeyEvent(LogicalKeyboardKey.escape);
await tester.pump();
```

The test's windows are told as they gain the keyboard and not as they lose it, so there it does not go by a click elsewhere: call `close`.

In the desktop test app, set `CANEY_DESKTOP_ANYWHERE` to the output folder, `CANEY_DESKTOP_ANYWHERE_HOW=person` and
`CANEY_DESKTOP_ANYWHERE_CONTENT=material` to try a `MaterialApp` with an autofocus field and a resize after its first frame.

What was run where: `tool/desktop_test/MEASURED.md`, "The quick window".
