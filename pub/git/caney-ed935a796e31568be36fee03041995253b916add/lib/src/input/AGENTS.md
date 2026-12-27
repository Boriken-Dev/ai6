# The keys and the pointer of an app that shows another computer

`package:caney/input.dart` (also in `caney.dart`): the keys a system takes for itself go to the app, a picture of the app's is the pointer, and
the pointer is locked while its motion is told. For a view of another computer, a game, a drawing tool. Each is a widget around the view, on every
system: where a system cannot, the value says so, nothing is thrown, and an app writes no platform test.

```dart
enum SystemKeys { free, held, needsFullScreen, unavailable }   // who has them now: the system, the app, the system until full screen, the system always
ValueListenable<SystemKeys> get systemKeys;                    // what is true, not what was asked
class SystemKeysArea extends StatefulWidget {
  const SystemKeysArea({bool enabled = true, required Widget child});
  static void askAgain();                                     // after the way out, for a button beside the view
}

class PointerPicture {                                         // straight RGBA, `width * height * 4` bytes; ArgumentError otherwise
  PointerPicture(Uint8List rgba, {required int width, required int height, Offset hotSpot = Offset.zero, double scale = 1});
}                                                              // hotSpot in the picture's pixels; scale: its pixels to a logical pixel
class PointerPictureArea extends StatefulWidget { const PointerPictureArea({required PointerPicture? picture, required Widget child}); }

abstract interface class PointerLock implements ValueListenable<bool> {   // value: whether it is locked
  static PointerLock of(BuildContext context);                 // of the PointerLockArea around it
  bool get available;
  void request();                                              // in the person's click; a refusal leaves the value false
  void release();
}
class PointerLockArea extends StatefulWidget { const PointerLockArea({required ValueChanged<Offset> onMotion, required Widget child}); }

// package:caney/testing.dart, not in caney.dart: the keys and the lock in an app's widget test
final class TestInput {
  TestInput({SystemKeys keys = SystemKeys.held, bool locks = true});   // in place until dispose; one at a time
  SystemKeys keys;                                             // what the system answers an area that asks; set it to change that
  void wayOut();                                               // what Ctrl+Alt+Shift+Escape does
  bool get locked;  void move(Offset delta);  void endLock();  void dispose();
}
```

```dart
SystemKeysArea(
  child: PointerLockArea(
    onMotion: remote.moveBy,
    child: PointerPictureArea(
      picture: remote.pointer,                                 // null: the ordinary pointer
      child: Focus(autofocus: true, onKeyEvent: remote.key, child: remote.view),
    ),
  ),
)
```

## The way out

**Ctrl+Alt+Shift+Escape gives back the keys and the pointer, on every system, and no app can turn it off.** It is heard before the focus tree and
beside any handler of the app's; the app does not get its Escape (it did get the three modifiers, and gets their key-ups). Say it to the person
where the keys are held. The systems keep ways of their own: Ctrl+Alt+Del on Windows; in a browser F11, or Escape held, for full screen, and Escape for
the pointer; what a Wayland compositor has (GNOME: Super+Escape by its settings, not tried); a click on another window. In Chrome and Edge the
chord may end full screen as well, its Escape being the browser's again.

After the way out the keys stay with the system until the person comes back: a press on the area, the focus or the window left and come back to, or
`SystemKeysArea.askAgain()` from a button beside the view, while the focus is still inside.
The pointer stays free until the next `request`.

## The system's keys

- `SystemKeysArea` holds the keys while the focus is inside `child` and its window is the active one, and at no other time. It gives them back as the
  focus leaves, as the window stops being active or closes, as the widget goes or is not `enabled`, at a hot restart and as the process ends. Two
  areas: the one with the focus has them.
- The keys come as every other key does, through the focus tree and `HardwareKeyboard`. A key that was down as the keys were let go gets its key-up.
- `systemKeys` is one for the app. Show the person when it is `held`, and with `needsFullScreen` offer full screen (`WindowFullscreen`).
- A shell's shortcuts above the area: ask `BoundShortcuts.specOf` first, as for any widget that takes every key (`lib/src/shell/PIECES.md`).

| System | The keys | How, and what stays the system's |
| --- | --- | --- |
| Windows | `held`; **not yet run with a person** | A low-level keyboard hook, only while held. Taken: the Windows keys, Alt+Tab, Alt+Esc, Alt+F4, Alt+Space, Ctrl+Esc (F11, Escape and the rest come to an app anyway). Ctrl+Alt+Del stays Windows'. Windows+L: not tried |
| Linux, Wayland | `held` where the compositor has `keyboard-shortcuts-inhibit` and grants it | The compositor decides, may ask the person, and may end it: the value follows it |
| Linux, X11 | `unavailable` | Only a grab of the whole keyboard would do, which a program that hangs would keep |
| macOS | `unavailable` | Needs the Accessibility permission, which caney never asks for |
| Chrome, Edge | `held` in full screen, else `needsFullScreen` | `navigator.keyboard.lock` of the view's own window. Alt+Tab and Escape come to the app; **F11 stays the browser's** and leaves full screen |
| Firefox, Safari | `unavailable` | They have no such call |
| Android, iOS | `unavailable` | Not tried |

**A program that hangs keeps no key.** On Windows each key waits for the hook, which runs on the window's thread: when it does not answer in
`LowLevelHooksTimeout` (a second at most) Windows goes on without it. So while the keys are held, a slow frame of the app delays the typing of the
whole session by as much: hold them for the view that needs them. A hook Windows has taken away for being late is set again at the next key. On Wayland a
second isolate lets go of the keys and the pointer once the app's has not run for 3 seconds. That, too, counts as the way out: the app is told when it goes on.

## A picture as the pointer

- Over `child` the pointer is `picture`; outside it, and with null, the ordinary one. Make a `PointerPicture` once for each picture the other side sends and give
  the same object again: the last 32 are kept ready, and the rest are freed.
- `scale` is how many of the picture's pixels make a logical pixel: 2 for one made for a screen of 200%. It is resampled for the screen the window is on.
- It is the system's own pointer on Windows, Linux and in browsers, so it moves with no delay of the app's. On macOS, and for a picture a system does not take
  (a browser: larger than 128 logical pixels a side), the pointer is hidden and the picture drawn in the widget, a frame behind, cut at the area's edge.
- A cursor that a `MouseRegion` inside `child` names wins there.
- Linux takes whole screen scales alone (GTK 3): on a screen of 150% the picture is made for 200% and the compositor makes it smaller.
- On Windows not through the engine's `createCustomCursor/windows`: its `deleteCustomCursor` does not free the cursor.

## The pointer's lock

- Call `request` from the click's handler, nothing awaited before it. The pointer is hidden and stays; `onMotion` tells each motion **in logical pixels, x to the
  right and y down, with the person's own speed and acceleration**. Not in it: the raw counts of the mouse.
- It ends with `release`, the way out, Escape in a browser, as the focus leaves `child`, as the window stops being the active one, and as the widget goes. On
  Windows and X11 the pointer is then where it was. Buttons and the wheel come as ever, at the place where the pointer is kept.

| System | The lock |
| --- | --- |
| Windows (**not yet run with a person**), Linux on X11 | The pointer is put back in the middle of the area at each motion. Nothing is confined, so a program that hangs leaves it free |
| Linux, Wayland | `pointer-constraints` and `relative-pointer`; `available` is false for a compositor without them |
| macOS | `available` is false until it is seen with a mouse that moves (below) |
| Browsers | Pointer Lock on the view's own element and document. A browser may refuse a new one for about a second after Escape |
| Android, iOS | `available` is false |

## Gotchas

- What was tried, and what a person at the machine has yet to see: `tool/desktop_test/MEASURED.md` and `tool/browser_test/MEASURED.md`, "Keys and pointer".
- **Linux, the runner's main window and a second one**: Flutter takes the focus out of the second window's widget as the person comes to it, and a second press gives
  it back; not with a main window made in Dart (`lib/src/windows/AGENTS.md`). The system's keys follow the window itself.
- **Linux on X11, the second window**: its lock was refused in every run under Xwayland, the value staying false; the first window's was given.
- **Why macOS has no lock yet**: its calls need no permission, and are still answered to a watcher in a program that hangs. Not known is whether each motion is told once while the mouse is
  parted from the pointer, and whether a program that hangs, loses the front or is killed keeps the person's mouse. `tool/desktop_test/check_macos.sh --only lock` answers both, with somebody to move the mouse.
  A lock has to read the motion from a monitor of the app's events: the engine tells no hover that stays in its place. And it needs the watcher in any case: the
  pointer a hung program hid stays hidden while that program is in front.
- **An app's tests** take nothing from the machine: under `flutter test` the keys and the lock are `unavailable`, and a picture is drawn in the widget. `TestInput` plays a system that has them. The
  chord sent by the tester's keyboard works too, after `pump(Duration.zero)`: a plain `pump()` runs no timer. An integration test on a device is the app itself, and takes them; `--platform chrome` has the test page's.
- caney's own tests replace `keyHold`, `pointerHold` and `pictureCursors` (`lib/src/input/`): **never set the hook, lock the pointer or send input in a test on a person's machine.**
