# Keys that work in every program

`package:caney/anywhere_keys.dart` (also in `caney.dart`): shortcuts of a `ShortcutTable` that work while the person is in another program. The shortcuts themselves, their chord text and
the settings where a person changes them: `lib/src/shell/PIECES.md`, "Command palette and shortcuts".

```dart
const ShortcutSpec.anywhere({required String id, required String what, String? keys});   // in shell.dart

abstract final class AnywhereKeys {
  static Future<void> follow(ShortcutTable table, Map<String, VoidCallback> actions);
  static ValueListenable<Map<String, AnywhereKey>> get states;   // by the shortcut's id
  static Future<void> clear();
}
final class AnywhereKey { final AnywhereKeyState state;  final String? chosen; }
enum AnywhereKeyState { on, taken, waiting, refused, unusable, notHere }
```

```dart
const shortcuts = [
  ShortcutSpec(id: 'palette', what: 'Open the palette', keys: 'Mod+K'),
  ShortcutSpec.anywhere(id: 'note', what: 'Take a note'),              // none until the person gives it some
];
void useKeys(Map<String, String> theirs) {                             // at the start, and from ShortcutSettings.onChanged
  table = ShortcutTable(shortcuts, overrides: theirs);
  AnywhereKeys.follow(table, {'note': openNote});
}
```

- **Such a key is taken from every other program**, so give no `keys`, and let the person choose them; or keys that nobody else uses. A default counts from the first start.
- **`follow` with every new table**, and what did not change is left as it is. It asks for the specs made with `ShortcutSpec.anywhere` that have keys and an action, and lets go of all others. The app's
  end lets them go too. They work in the app's own windows as well: leave them out of the actions of `bindings`.
- **An action runs once a press**, however long the keys are held, and not at all once the app does its last work. `raise` in it brings a window to the front, as after a click. While the person presses
  keys in `ShortcutSettings` a press goes there and not to its action.
- **`ShortcutSettings` says under the row what the system says** (`ShellWords.shortcutAnywhere`, `shortcutNone`), and has a button that takes standard keys away (`shortcutTakeAway`): the override
  `ShortcutTable.none`, so that the app asks for none and other programs have them. By itself an app reads `states`:

| | |
| --- | --- |
| `on` | They work. `chosen` is the system's own text for the keys where the person or the desktop chose them: show it, for they may not be those of the table |
| `taken` | Another program has them. They are asked for again every half minute |
| `waiting` | Wayland: the desktop asks the person. What comes of it is told |
| `refused` | Wayland: the person said no, or the desktop gave no keys. It is asked again when the table's keys change, or at the next start |
| `unusable` | Keys that others need, or that this keyboard does not have |
| `notHere` | A page, a phone, a desktop that has no such thing, a session of Windows without a desktop (a service, ssh), a test without `TestAnywhereKeys`. On Wayland it may be so for a while: an app started at sign-in can be there before the portal, which is asked as it comes |

- **`unusable` everywhere**: with neither Ctrl, Alt nor Cmd (F13 to F24 need none); a letter, a digit, a mark or an editing key with only one of these and no Shift, but for Space and the backquote;
  Tab, Escape, Alt+F4 and Ctrl+Alt+Delete. On macOS also Option with a letter, a digit, a mark or an editing key, with Shift or without: it types a character there.

## By system

| | |
| --- | --- |
| Windows | `RegisterHotKey`, on a thread of its own. `unusable` besides: the Windows key and F12, which Windows keeps, and Ctrl+Alt with what types a character by AltGr on a keyboard the person has. A program run as administrator in front takes no keys from it |
| Linux, X11 | A grab over a connection of its own, also while Caps Lock or Num Lock is on. The app acts on these keys alone, and what is typed while they are held goes to the program in front, but for one gap: a key held for over about 0.6 seconds repeats, X gives this app the whole keyboard at each repeat, and what is typed in the moment until it has given it back, some milliseconds, reaches neither the app's code nor the program in front. A letter still held once Ctrl or Alt is let go types nothing: until it is let go too, the app has it with any of the chord's modifiers, but for those another program has. Asked for anew when the keyboard's layout changes. **Not tried in a real session of X11** |
| Linux, Wayland | The GlobalShortcuts portal: KDE Plasma and GNOME 48 on. **The person is asked, and may give other keys than those of the table**; the desktop's own settings change them later. It knows the app by its `.desktop` file, named by the app's id (`APPLICATION_ID` in `linux/CMakeLists.txt`): without one it may refuse, which is `notHere`. sway and other small desktops have none: let the person bind a key there to a start of the app with a word of its own (`OneApp`, `lib/src/one_app/AGENTS.md`) |
| macOS | Carbon's hot keys, for which no permission is asked. Run on macOS 15.7 with one chord, on an American keyboard. A digit is the one of the row over the letters, never the keypad's. F21 to F24 are on no Apple keyboard: `unusable` |

## Tests

`TestAnywhereKeys` (`package:caney/testing.dart`) stands in from when it is made until `dispose`; without one a test takes no keys from anybody.

```dart
final system = TestAnywhereKeys();
addTearDown(system.dispose);
system.answers['Ctrl+Alt+N'] = const AnywhereKey(AnywhereKeyState.taken);   // all others are had
// ... the app calls AnywhereKeys.follow ...
system.press('Ctrl+Alt+N');                       // in another program
system.change('note', const AnywhereKey(AnywhereKeyState.on, chosen: 'Meta+N'));
system.asked;                                     // ids
```

What was run where: `tool/desktop_test/MEASURED.md`, "Keys that work in every program".
