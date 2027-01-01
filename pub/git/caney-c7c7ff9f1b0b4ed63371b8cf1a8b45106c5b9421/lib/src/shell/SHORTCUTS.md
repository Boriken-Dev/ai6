# Shortcuts

`package:caney/shell.dart`: the app's keys in one table, bound to actions, shown to the person and changed by them. The
command palette is in [PIECES.md](PIECES.md); keys that work in every program are in [../anywhere_keys/AGENTS.md](../anywhere_keys/AGENTS.md).

```dart
SingleActivator chord(LogicalKeyboardKey key, {bool shift = false, bool alt = false});   // Cmd on macOS, Ctrl elsewhere
class ShortcutSpec { const ShortcutSpec({required String id, required String what, String? keys,
                        Set<LogicalKeyboardKey> also = const {}, bool repeats = true, bool reserved = false});
                     const ShortcutSpec.note({required String id, required String what, required String shown});
                     const ShortcutSpec.anywhere({required String id, required String what, String? keys}); }   // in every program: anywhere_keys/AGENTS.md
class ShortcutTable {
  ShortcutTable(Iterable<ShortcutSpec> specs, {Map<String, String> overrides = const {}});
  List<ShortcutSpec> get specs;  List<String> get rejected;
  SingleActivator? activator(String id);  String? keys(String id);  List<({String keys, String what})> get help;
  Map<ShortcutActivator, VoidCallback> bindings(Map<String, VoidCallback> actions, {bool Function(BuildContext focused)? leaveTo});
  BoundShortcuts bind(Map<String, VoidCallback> actions, {bool Function(BuildContext focused)? leaveTo});
  FocusOnKeyEventCallback handler(Map<String, bool Function()> actions, {bool Function(BuildContext focused)? leaveTo});
  Map<String, String> get overrides;                                    // the person's own, without those rejected: what the app keeps
  static const none = 'none';                                           // the override that leaves a shortcut without keys
  ShortcutSpec? takenBy(String keys, {String? except});   static String? chordOf(KeyEvent event);   // the chord a key-down says
  static SingleActivator? parse(String text);   static String shown(String text);   // chord text as keys() writes it here
}
class ShortcutSettings extends StatefulWidget {   // the table's shortcuts in a SettingsGroup, changed by pressing others
  const ShortcutSettings({String? title, required ShortcutTable table, required ValueChanged<Map<String, String>> onChanged});
}
final class BoundShortcuts { Map<ShortcutActivator, VoidCallback> get bindings;  ShortcutSpec? specOf(KeyEvent event); }
```

- Chord text is modifiers and a key joined by `+`: modifiers `Ctrl`/`Control`, `Cmd`/`Command`/`Meta`/`⌘`, `Shift`/`⇧`, `Alt`/`Option`, and `Mod` (Cmd on macOS, Ctrl elsewhere); keys are
  letters, digits, `, . / ` = -`, `Esc`, `Tab`, `Space`, `Enter`, `Backspace`, `Delete`, `Home`, `End`, `PageUp`, `PageDown`, `Up`, `Down`, `Left`, `Right`, `F1`..`F24`, in any case.
  `parse` is null for anything else. The text is `Chord` and `chordLabel` of `package:caney_core/chords.dart`; this table only turns a canonical name into a `LogicalKeyboardKey`. A default that is not a chord, or two specs with one id, is an assertion.
- `overrides` map an id to chord text or to `ShortcutTable.none`; a blank one is the default. One that is not a chord, names no spec or names a note is skipped, its id is in `rejected`, and the default stays. `keys` shows
  `Mod` written as `Ctrl`, and the rest of an override as the person wrote it; on a Mac both in Apple's symbols and order (`⌃⌥⇧⌘` before the key: `⌃⌘I`), a chord
  inside a note's text too. A `note` is a line for the help sheet with no binding.
- `ShortcutSettings` gives `onChanged` all the person's keys; keep them and give a new table with them. Keys another shortcut has are refused and it says which; Escape or leaving changes nothing, and Android's Back only ends the wait. Keys the
  system or the browser keeps (Ctrl+W, Alt+F4) never reach the app, so they cannot be pressed there; say so where that matters. A `ShortcutSpec.anywhere` may have no keys: "None", until the person
  presses some; one with standard keys has a button that takes them away. What the system says of them stands under it.
- `also` adds logical keys pressed alone, without Ctrl, Cmd, Alt or Shift. These keys stay fixed when `keys` is changed or removed. `keys(id)` and `activator(id)` describe the editable chord only.
  Leave `keys` out for a remote-only shortcut. It is left out of help and settings, and overrides for it are rejected. The set can be built at run time and can be empty on systems with no such keys.
  If two specs claim one of these keys, including through an unmodified default chord, the table asserts. An override that takes another spec's `also` is rejected, `takenBy` answers for these keys
  too, and settings names their owner (`ShellWords.shortcutKept`). A `Set` of keys cannot be a constant, so a spec with `also` is not `const`, nor is a list with one.
- `bindings` is for a `CallbackShortcuts` and uses only specs with an action. If two specs have the same editable chord, the later action takes it. By default a held key repeats. With `repeats: false`
  the press acts once, and until the key comes up its repeats reach nothing: not another shortcut that the key is with the modifiers held by then, not what the action gave the focus to (the
  button of a dialog it opened), and not a remote's arrows. This holds for `also` too. A key let go in another program is not heard, so the app forgets the keys it holds as spent when it is resumed.
- **Android's Back key** (`goBack` in `also`) acts once a press whatever `repeats` says, and a press that is taken is taken whole, its release too: Android would run its own Back for a release left to
  it. Android gives an app this key only where predictive back is off, so what is to happen at every Back is a `PopScope`'s.
- A key without Ctrl, Cmd or Alt is left to a focused text field if its logical key types, edits, moves the caret, or belongs to an input method. That includes letters, punctuation, arrows, Tab,
  Enter, Page Up, End and a remote's OK. Chords, `Esc`, function keys, and non-editing keys such as Channel Up and Guide can fire in a field. The rule uses the logical key, not whether this event
  carries a character. A chord with Ctrl and Alt does not
  fire for a character typed with AltGr, which Windows reports as those two. `leaveTo` is told the
  context of the widget that has the focus; when it answers true, no shortcut of the table fires and the key goes on to that widget (a terminal that takes `Ctrl+K`),
  but one marked `reserved`, which fires all the same.
- `handler` goes in `Focus.onKeyEvent` and uses the same rules. A true result handles the press, and a false result leaves it to the next focus handler without running another action in the table.
  Key-up is ignored. For a shortcut without repeats, the repeats reach nothing only where its press was accepted. Where arrows steer, a held OK of one with `repeats: true` repeats only below the
  `ShellReachScope`, and only while the focus stays. Where a remote steers, give the `Focus` the handler itself ([ARROWS.md](ARROWS.md#channel-keys-and-a-notice-over-the-picture), with a
  television example; [what its arrows turn](ARROWS.md#where-the-app-cannot-know-steeringautomatic)).
- **A widget that takes every key** (a view of another computer) keeps the shell's shortcuts above it from firing, since a key it handles goes no further. `bind` gives the same
  bindings as an object to ask: in its key handler the widget answers `ignored` when `specOf(event)` is not null, and takes the key otherwise.

  ```dart
  late final shortcuts = table.bind(actions, leaveTo: (focused) => remote.hasFocus);   // kept as long as the bindings are
  // above: CallbackShortcuts(bindings: shortcuts.bindings, child: ...)
  KeyEventResult onKey(FocusNode node, KeyEvent event) {
    if (shortcuts.specOf(event) != null) return KeyEventResult.ignored;                // the shell's, its key-up too
    send(event);
    return KeyEventResult.handled;
  }
  ```

  **Answer `ignored` and run nothing**: the `CallbackShortcuts` above hears the key next and runs the shortcut. A handler that calls the spec's action as well runs it twice.

  `specOf` decides at the key-down by the rules of `bindings`, and gives the same answer for that key's repeats (a shortcut without repeats has none: they reach no widget) and its key-up, whatever the modifiers did since: with Ctrl let go
  before F11, the widget does not see an F11 come up that it never saw go down. Every key event has to be asked about. Only a chord's last key is kept: its modifiers went to the
  widget as they were pressed, and their key-ups follow, so the other side sees `Ctrl+Shift` go down and up with nothing between. What else such a widget does is its own: send
  with a key-up what its key-down sent (the character has changed when Shift is up first), let everything go when the focus or the window's focus leaves (Flutter's focus stays
  where it is when a person switches to another program, and no key-up comes), and drop the key-up of a key it no longer holds.
