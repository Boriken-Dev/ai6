# What a person does: copy, open, remove or confirm, choose a file, search

`package:caney/shell.dart` (also in `caney.dart`). Words are `ShellWords`' (`copy`, `copied`, `notCopied`, `copyRefused`,
`closeDialog`, `openAddressAsk`, `open`, `cancel`, `address…`, `keepIt`, `fileThere…`, `search`, `clearSearch`).

## Copy and say so

```dart
CopyButton(String text, {String? tooltip, String? label, IconData icon = Icons.copy, FocusNode? focusNode,
    bool autofocus = false, ValueChanged<bool>? onCopied});
CopyableText(String text, {String? tooltip, TextStyle? style});
Future<bool> copyAndSay(BuildContext context, String text, {String? done});   // true: it is on the clipboard
```

```dart
CopyButton(code, tooltip: 'Copy the code')             // over a block of code: the icon alone, the size of a ToolButton
CopyButton(report, label: 'Copy the report')           // with words, which are `Copied` for a moment
CopyableText(invitation, tooltip: 'Copy the invitation')                     // the value and its button
ShellMenuItem(label: 'Copy the address', onPressed: () => copyAndSay(context, address, done: 'Address copied'))
```

- **Nothing is awaited before the copy**, so it works in a browser, from the window that was pressed in. Call `copyAndSay` from
  the click or key itself.
- **It says so** where it was pressed: the button is a check for two seconds and a screen reader is told; `copyAndSay` shows a
  notice (`ShellNotices` above `context`, none without one) in the place of the one shown.
- **Refused**, the text stays on screen, selected, with the keys on it: in its place for `CopyableText`, with `copyRefused` under
  it; in a dialog for the other two, although the button or the menu has gone meanwhile. They need a `Navigator` above them.
  `onCopied` and the answer of `copyAndSay` say which it was.
- **Not for a secret.** A password, a key or a code goes by `copySecret` and `SecretText` ([SECRETS.md](../files/SECRETS.md)):
  marked private, cleared again, never shown by a refusal. What is copied here is in no notice and no log, and `done` names what
  was copied, never holds it.

## Open an address, or show it first

```dart
Future<bool> openAddress(BuildContext context, Uri address, {Set<String> trusted = const {}, bool mail = false});
Future<bool> openAddressText(BuildContext context, String address, {Set<String> trusted = const {}, bool mail = false});
// true: the system opened it
Future<void> showAddressText(BuildContext context, String address);      // shown and copied, never opened
```

```dart
onTap: () => openAddress(context, link, trusted: {'docs.example.org'})   // of another's text: no other host unasked
onTap: () => openAddressText(context, written, mail: true)               // a link as a document holds it
```

- For an address that is **another's**: in a message, a document, what a server said. One of the app's own goes to `openLink`.
- **The person sees it whole** first, from left to right, its host in bold on a ground of its own (a screen reader: "host: ..."),
  with a button that copies it, Cancel (which has the keys) and Open. Escape and Back cancel. Open opens in its own press, so a
  browser gives the tab, and is a `HeldBack` (below): no press in the dialog's first half second.
- **The end of a long host** (over 40 characters, of three parts or more) is said first: `Its host ends in bank.example`, so
  that whose it is stays in view in a narrow window with large text.
- **A host is shown, and opened, as a browser goes to it**: in ASCII and lower case, a host in other letters as `xn--`
  (RFC 3492), a number as its four parts (`127.1`, `0x7f.1` and `2130706433` are `127.0.0.1`), an address of the sixth version
  in its short form. Under a host in other letters, `Its host reads as` and the letters, hidden ones shown.
- **Not read as another**: a host a browser would refuse (a number out of range, a forbidden character, a part over 63
  characters or a whole over 253) or map to other letters than small ones (full width, `İ`, a soft hyphen, letters not composed)
  is not opened. What a browser takes and caney does not follow is refused too. Its rules are `lib/src/shell/web_host.dart`,
  their data `tool/host_forms.mjs`'s. The two rules of UTS 46 on joiners and on mixing directions are not checked: such a
  host is opened in ASCII as shown, and it is the browser that refuses it.
- **Not opened**, and shown with why and a button that copies it: a scheme but `http` and `https`, no host, a user name before
  the host (trusted or not), a host as above, and an address the system did not open. Nothing throws for what another wrote.
- **A text** (`openAddressText`) that is no address, or holds a space, a control, a backslash or a hidden character, is shown as
  written, those shown as `<U+202E>`, and copied so.
- **`mail`** (off) offers a `mailto` with someone in it: the hosts after each `@` set off, read under it where in other letters. One with a coded
  line end anywhere but in its `body` is not opened: a mail program may read a further recipient there.
- **`showAddressText`** is the same dialog with no Open, for a text whose addresses are not to be opened from the app at all.
- `trusted` are hosts the app names, in either form, case and a final dot aside: that host alone, no host under it, on any port,
  over `https` alone.
- Left while the system is opening it, the answer is still the system's.
- It needs a `Navigator` above `context`.

## Ask before removing, or before another step

```dart
Future<bool> confirmRemoval(BuildContext context, {required String title, required String action, String? body,
    Widget? content, String? keep});   // true: the person pressed `action`
Future<bool> confirmAction(BuildContext context, {required String title, required String action, String? body,
    Widget? content, String? cancel});   // the same for a step that takes nothing away
```

```dart
if (!await confirmRemoval(context, title: 'Delete the run?', body: 'Its 14 frames go with it.', action: 'Delete the run')) return;
if (!await confirmAction(context, title: 'Sign out?', action: 'Sign out')) return;
```

- **The keys are on keeping** (`keep`, else `ShellWords.keepIt`): Enter and OK keep, as do Escape, Back and a press beside it.
- The removing button is filled in `LookTokens.danger` and **named by what it does**, never "OK" or "Yes".
- `content` for more than words (what depends on it, a list); it scrolls. It is shown in place of `body`.
- The removing button is a `HeldBack` (below): it takes no press in the dialog's first half second.
- A `showShellDialog`: a sheet at the bottom of a narrow window, its words selectable, in the window of `context`. It needs a
  `Navigator` above it.
- **`confirmAction`** is that dialog with the action as any filled button of the theme, not in the colour of danger, and `cancel`, else
  `ShellWords.cancel`, as the button with the keys. For a step a person may not have meant, as signing out.

## A file that is there, or is to be made

```dart
Future<NewFileAnswer> pickExistingOrNewFile(BuildContext context, {String? name, String? start,
    List<String> accept = const []});
// PickedNewFile(path), NewFileCancelled(), NewFileRefused()
```

```dart
if (pickersGivePaths)                                                  // package:caney/window_files.dart
  TextButton(
    onPressed: () async {
      if (await pickExistingOrNewFile(context, name: 'runs.db', accept: ['.db']) case PickedNewFile(:final path)) {
        openOrMake(path);                                              // look which it is
      }
    },
    child: const Text('Choose the database…'),
  )
```

- For a path the app will open, or make where there is nothing. The system's save dialog offers to replace a file that is there,
  which is not what happens then, so the person is first asked **Is the file there already?** (Cancel; A new file; It is there),
  and gets the dialog of `pickFiles` for one file, or that of `pickNewFile` ([files](../files/AGENTS.md)). The question says that
  nothing is written yet.
- The keys are on **It is there**: the open dialog never offers to replace a file.
- **Look at the path** before reading or writing: what the person said is not the answer, and `PickedNewFile` is it for both.
- `name` is suggested for a new file, `start` is where both dialogs open, `accept` is what a file that is there may be. The
  new file's dialog has no `accept`: its kind is that of `name`.
- `NewFileRefused` at once, with nothing asked: where `pickersGivePaths` is false, in a window where a call of this has not
  answered yet, and on Windows in one with a file dialog open. On macOS and Linux caney does not know of another call's dialog.
- `NewFileCancelled` where the person left the question (Cancel, Escape, Back, a press beside it) or the dialog, and where the
  app went while the question was open. Should what asked go and its window stay, the dialog still comes: look at `mounted`
  before using the answer.
- A `showShellDialog` in the window of `context`, so it needs a `Navigator` above it.

## A button that was just put under the pointer

```dart
HeldBack({required Widget child, Duration time = const Duration(milliseconds: 500)});
```

```dart
actions: [TextButton(autofocus: true, ..., child: Text('Not yet')), HeldBack(child: FilledButton(onPressed: send, child: Text('Send')))]
```

- For the button of a dialog that removes, opens or sends; `confirmRemoval`, `confirmAction` and `openAddress` have it. The button that keeps
  is not held back.
- For `time` from when it is first built, `child` takes no pointer, no key that presses (Enter, Space, a remote's OK, a pad's
  A) and no action of a screen reader, and looks as always: a press then does nothing. So the second press of a double click
  does not land on what the first one brought. A held key never presses it, however long.
- **In a widget test** `pumpAndSettle` may use up that time: before a press that is to work `pump` past it, and for a double
  click that is to do nothing press again after short `pump`s.
- **A held key opens one dialog**: `showShellDialog` stops the repeats of every key that is down as a dialog opens or closes,
  until it is let go.

## A search field

```dart
SearchField({TextEditingController? controller, FocusNode? focusNode, ValueChanged<String>? onChanged,
    ValueChanged<String>? onSubmitted, String? hint, InputBorder? border, bool autofocus = false, bool enabled = true});
```

```dart
SearchField(hint: 'Find a run', onChanged: (text) => setState(() => query = text))
```

- A magnifier, the text and, once there is some, a button that clears it and leaves the keys in the field. `onChanged` is told
  of that too. `hint` (else `ShellWords.search`) is what a screen reader calls it.
- Its icons are a tool's size: `ShellLook.toolIconSize` ([AGENTS.md](AGENTS.md)), for every tool of the shell at once.
- **Escape clears first and goes on next**: with text it empties the field, one press once, however long it is held; empty, the
  key is whoever's above, so a dialog closes and a page in an [EscapeLeaves](PIECES.md) is left. The field's own menu has it
  before that, and with a word being composed the first Escape only ends the composing.
- By arrows it is a field as any other ([ARROWS.md](ARROWS.md)): they pass it, OK or a letter begins to type.
