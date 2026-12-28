# An icon in the tray

`package:caney/tray.dart` (also in `caney.dart`): the app's icon in the notification area of Windows, the panel of a Linux desktop and the menu bar of macOS, with its menu.
For an app that lives on with no window, `lib/src/windows/LIFE.md` says how.

```dart
final class AppTray {
  static Future<AppTray> show({required TrayLook look, required List<TrayItem> Function() menu, VoidCallback? onOpen});
  ValueListenable<TrayState> get state;
  void update(TrayLook look);
  Future<void> remove();
  static const patience = Duration(seconds: 2);   // a tray that went is told after it
}
enum TrayState { shown, noTray, notHere }
class TrayLook { const TrayLook({required String tooltip, required void Function(Canvas canvas, Size size, Brightness bar) paint}); }
class TrayItem {
  const TrayItem(String label, {VoidCallback? onPressed, bool? checked, bool enabled = true, List<TrayItem>? children});
  const TrayItem.divider();
}
```

```dart
final tray = await AppTray.show(
  look: look(waiting),
  onOpen: () => windows.main?.raise(),
  menu: () => [
    TrayItem(waiting == 0 ? 'Open' : 'Open ($waiting waiting)', onPressed: () => windows.main?.raise()),
    TrayItem('Allow for an hour', checked: allowed, onPressed: toggleAllowed),
    const TrayItem.divider(),
    const TrayItem('Quit', onPressed: quitApp),
  ],
);
// as something changes:
tray.update(look(waiting));
```

- **One icon an app** (`StateError` for a second until `remove` has completed). `show` completes once it is known whether the person has it, 10 seconds at most; nothing waits for it, so
  do not hold the first window up with an `await`.
- **`state`**: `noTray` is a desktop without a tray, or none now; the icon comes by itself with the tray. A tray that starts again within 2 seconds is not told. It is `shown` only while the tray is known to have the icon: one that ends is noticed
  within a second on Windows, at once on Linux, and within 10 seconds where only the app's own connection to the session bus ended. A session bus that ends altogether ends the app, `lastWork` done: GLib sends it a SIGTERM. `notHere` is a page, a phone,
  and a test without `TestTray`. No error is thrown for any of these. The main window follows it: `LIFE.md`.
- **A click calls `onOpen`**, Enter on the icon too; the other button opens the menu. Without `onOpen` a click opens the menu. There is no double click: it is two clicks, so `onOpen` does the
  same twice without harm. After either, `raise` brings the window to the front on Windows; elsewhere the system may keep it behind.
- **The menu is asked for as it opens**, so it is always of now; what makes it is quick, for the menu waits. A menu that is open stays as it is, and its lines do what they say, whatever `update` or
  another menu came meanwhile: a line acts by its closure, so let that hold an id and not a place in a list. An error in it is reported, and the menu is empty then.
- **The first line says what matters**, and opens the app: some Linux panels show no tooltip, or send no click.
- **`paint` draws the icon** at each size the system wants, 16 pixels upwards, again as the bar turns light or dark or `update` is called. Draw a shape that reads at 16 pixels, and tell a state by the
  shape as well as the colour: **macOS colours the icon itself, only where it is opaque counts there.** There is no badge and no balloon: draw a mark, and use `AppNotifier` for a notice.
- **`update`** gives another look and tooltip (Windows shows 127 characters of it), and has a panel that keeps the menu ask again. For what changes all the time call it once a second at most.
- **`remove`** takes the icon away while the app goes on; a hidden main window comes back, minimised. As the app ends the icon goes by itself, after `MainWindow.lastWork` is done.
- **While the last work runs every line is off but the one whose `onPressed` is `quitApp` itself**, so write it so and not as a closure: chosen again after 5 seconds it ends an app whose work never
  does. A line with `children` still opens, theirs off too. A click still calls `onOpen`.
- Labels are shown as they are written: no `&` or `_` marks a key. A line with `children` calls no `onPressed`. One with neither is a line of information and drawn as off; one with an `onPressed` and an
  empty label is an error (an assertion).
- An error in `paint` is reported, and the icon stays as it was; one in the first look is an app with no icon (`noTray`) until an `update` that can be painted.
- **A hot restart on Windows** leaves the hidden window of the icon before behind until the app ends; its icon goes. In development only.
- **As the person signs out of Windows** the icon's window holds that for 3.5 seconds at most, while `lastWork` runs, window places are written and a copied secret is cleared.

## By system

| | |
| --- | --- |
| Windows | `Shell_NotifyIcon`, on a thread of its own, so an open menu does not hold the app. Put back after Explorer starts again, and tried again while it is not up yet. Windows hides a new icon behind the arrow until the person drags it out; an app cannot change that. An app run as administrator has its icon too |
| Linux | A StatusNotifierItem and its menu (`com.canonical.dbusmenu`) over the session bus: KDE, sway's bar, waybar, XFCE, Cinnamon. **GNOME has none without the AppIndicator extension**: `noTray`. swaybar draws no menu and no tooltip. A panel that is not up yet is waited for 5 seconds, and one that comes later, answers late or refuses the icon gets it all the same: it is offered again, after a minute at most. A Flatpak needs `--talk-name=org.kde.StatusNotifierWatcher` |
| macOS | An `NSStatusItem`. The app goes on while its menu is open. The Dock's icon is there as well, also while the window is hidden. A full menu bar, or a camera's notch, hides icons, and says nothing |

## Tests

`TestTray` (`package:caney/testing.dart`) stands in from when it is made until `dispose`; without one a test puts nothing in anybody's tray.

```dart
final system = TestTray();                        // TestTray(state: TrayState.noTray) for a desktop without one
addTearDown(system.dispose);
// ... the app calls AppTray.show ...
system.click();                                   // onOpen
final menu = system.openMenu();                   // open for as long as the test likes
expect(menu.lines, ['Open', '[x] Allow for an hour', '-', 'Quit']);   // '(...)' is off, 'More > About' beside another
menu.choose('Quit');
system.state = TrayState.noTray;                  // the tray goes: told after AppTray.patience
await system.endSession();                        // the person signs out
system.look; system.there;
```

`dispose` takes the app's icon with it, so the next test may show its own.

What was run where: `tool/desktop_test/MEASURED.md`, "The tray".
