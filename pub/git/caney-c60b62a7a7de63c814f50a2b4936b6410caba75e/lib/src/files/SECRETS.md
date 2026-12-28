# A secret shown and copied

`package:caney/secret.dart` (also in `caney.dart`); `copySecret` and what it answers is in `window_files.dart` too. For passwords, keys and codes the app has and the person may read or take elsewhere.

```dart
class SecretText extends StatefulWidget {                 // dots, a button that reveals and one that copies
  const SecretText({
    required String id,                                   // which secret: another one hides what is seen
    required String name,                                 // "Password of mail.example": for a screen reader and the buttons
    required Future<String?> Function() fetch,            // asked at each press; null: not to be had now (locked)
    Duration hideAfter = const Duration(seconds: 30),
    Duration? clearAfter = const Duration(seconds: 30),   // of a copy; null: it stays
    TextStyle? style,                                     // over bodyMedium in 'monospace'
  });
  static const awayAfter = Duration(seconds: 15);
}

Future<SecretCopyAnswer> copySecret(BuildContext context, Future<String?> Function() fetch, {Duration? clearAfter = const Duration(seconds: 30)});   // never throws
sealed class SecretCopyAnswer
  SecretCopied({required SecretClearing clearing, Duration? after, required ValueListenable<SecretPlace> place})   // after is null for never
  SecretNotGiven()                                        // fetch gave null or no text, or the copy was called off meanwhile
  SecretFetchFailed()                                     // fetch threw
  SecretCopyRefused()                                     // not taken, or something newer was copied; always on a phone
enum SecretClearing { onTime, ifFocused, never }          // what will happen: tell the person this, not what was asked for
enum SecretPlace { going, stays, gone }                   // place: ifFocused turns to stays as the window loses the focus

Future<bool> clearSecretCopy({bool asked = false});       // now, as when the app locks, and calls off one still fetched; true: no secret of copySecret's is there.
                                                          // asked: from the press of a button that says it clears the clipboard
```

```dart
SettingsRow(
  title: 'Password',
  control: SecretText(id: '${login.id}/password', name: 'Password of ${login.title}', fetch: () => vault.password(login.id)),
)

// A menu entry or a shortcut, without the widget:
onPressed: () async {
  final answer = await copySecret(context, () => vault.password(login.id));
  if (answer is! SecretCopied) return say('It was not copied.');
  void tell() { if (answer.place.value == SecretPlace.stays) say('It stays on the clipboard until you copy something else.'); }
  answer.place.addListener(tell);                         // a browser's window that is left before the time
  tell();
}
```

**A row that is no secret** (a sign-in name) beside one that is: leave the place of the button that reveals free, and the values and the copy buttons line up, in a `SettingsRow` and in the cells of a table alike. `copyText` copies it, unmarked and
to stay.

```dart
SettingsRow(
  title: 'Sign-in name',
  control: Row(mainAxisSize: MainAxisSize.min, children: [
    Flexible(child: SelectableText(login.user)),
    SizedBox(width: 8 + ToolButton.sizeOf(context)),      // the space before a SecretText's buttons, and its first one
    ToolButton(icon: Icons.copy, tooltip: 'Copy the sign-in name', onPressed: () => copyText(context, login.user)),
  ]),
)
```

What belongs to the field and not to the secret (a label, "weak", when it was changed) goes in the row's `title`, `description` or `note`: beside the value it would take the secret's room as it is revealed.

## Rules

- **The widget holds a secret only while it is seen.** Give `fetch` the way to it, never the value; it is called at each press and its answer is dropped when the person pressed again, the row went or its `id` changed: then nothing is copied either. A `fetch` that never
  answers is asked again by the next press (one within 0.3 s of the last is a double click's). An `id` of the item and the field, not the row's number.
- **It hides again** after `hideAfter`; by the same button; at once when no window of the app can be seen (minimised, another tab), when a page opens over it (before that one moves), its section is left or its row goes; a frame after
  a dialog opens over it; and after
  `SecretText.awayAfter` with no window of the app in use, which is time to type it into the program beside, and too short to leave it on the screen. Then nothing of it is left in the widgets, the semantics or a tooltip.
  The words of its buttons and a `MenuArea`'s menu are no route and leave it seen; Flutter's `showMenu` is one and hides it. `fetch` may open a page or a dialog of its own to unlock the app: the secret is shown once that has closed.
- **Revealed** it is whole, wraps, and stands from left to right in the order it is typed, Hebrew and Arabic letters too. Digits have a line under them, signs a ground behind them, and what is not seen is its number (`U+00A0`): a space at an end or beside another, a tab, a control, a
  character of no width. One space between two characters is its ground alone. The text cannot be selected: the button copies it, and clears it.
- **Words** are `ShellWords`' (`secretShow`, `secretRefused` and the rest): say there what a null means in the app, "Locked". A wait is said after 0.3 s; a refusal stays until the next press.
- **A screen reader** hears the name and "hidden", and buttons named for the secret. A revealed one is read, letter by letter where the system can, when the person goes to it, and is not announced.
- **Call `copySecret` from the click or key, awaiting nothing before it.** What has to be fetched is fetched inside `fetch`: the browser takes the click for the copy and waits for it. Ask there for the person's fingerprint or password too, not before: another program's window may do it, and have
  the focus meanwhile. Once the contents are there the app's window needs it again: on Wayland it is waited for, for 3 seconds. What was copied while a secret was fetched stays, where the system lets caney see it, and the answer is `SecretCopyRefused`.
- **A copy is private** ([CLIPBOARD.md](CLIPBOARD.md)) and is cleared only while it is certain to be what is on the clipboard: what another program, or the app, copied later stays. A second secret has its own time, and the first keeps its own while the second is still fetched. The time counts while the computer sleeps:
  what is over by then goes within two seconds of the waking, by the time of day, and a clock that is set back does not lengthen it. `clearAfter: null` is never cleared by itself.
- **In a browser** that is certain only while the window it was copied in has had the focus without a break since the contents were there, since Chromium may not tell a page what was copied elsewhere. A window that was left, though for a moment or for another window of the app, clears
  nothing: `place` turns to `stays`, and `SecretText` says so beside a button, "Clear the clipboard", until the copy is gone. That button empties the clipboard whatever is there: the person's own act, which every browser allows. Of an app's own button
  call `clearSecretCopy(asked: true)`, awaiting nothing before it.
- **Errors of `fetch`** go to `FlutterError.reportError` with their type and no words, since these may hold the secret. The app's own log is the app's care.
- **`clearSecretCopy`** is about the last secret `copySecret` copied and any still being fetched, not about the clipboard. True: none of them is there, since it was taken off, something else was copied over it (which stays), or there was none.
  False: it is there, or may be; also when the system has not answered for 5 seconds, and what comes of its answer later is still taken off. A clearing the system refused is tried again, every 2 seconds
  at last and as the app closes, while the secret is certain to be what is there, one with `clearAfter: null` too: `place` is `going` then. `asked` differs in a browser alone, which cannot tell whose the contents are: they are emptied, whatever they are.
- **What caney cannot do**: a Dart string cannot be wiped from memory, it goes when the collector takes it; anybody can photograph the screen, and a program can record it; a clipboard manager may ignore the mark, and keep what was cleared.
- **In a test** use `TestDesktopFiles` for the copy, and pump `clearAfter` before the end, or `await clearSecretCopy()`: its timer is pending until then.

## A field

A password the person types and may reveal: what is copied or cut from it goes the way of `copySecret`. `SignInScreen` does this by itself.

```dart
class SecretField extends StatefulWidget {
  const SecretField({
    Key? key,
    Duration? clearAfter = const Duration(seconds: 30),
    required Widget Function(BuildContext context, EditableTextContextMenuBuilder menu) builder,
  });
}

SecretField(
  builder: (context, menu) => TextField(
    controller: password,
    obscureText: !seen,
    contextMenuBuilder: menu,
  ),
)
```

- **`builder` returns the field itself**, a `TextField` or a `TextFormField`; anything else throws, in every build. What goes around the field goes around the `SecretField`.
- **The field's `contextMenuBuilder` is `menu`**, or a builder that includes it. A `TextField` with its stock menu throws at build time, legacy selection controls throw on focus, and a menu without the supplied menu is closed when it opens. `null` is allowed.
- **Keep other fields and selectable text out of the decoration**. A field outside `SecretField` that shares the controller keeps its own copy behavior.
- **An `Actions` between the two** could pass a copy on to Flutter's ordinary one, so it is refused with the rest; one around the `SecretField` cannot.
- **A reveal button of the app's** goes in the field's decoration (`suffixIcon`) and needs nothing else. In a browser with semantics on (what a screen reader turns on) Flutter's web engine lets go of a field that loses the browser's focus while Flutter still
  types there, and throws "Null check operator used on a null value" as that field is revealed or hidden; `SecretField` keeps a mouse's or a finger's press and a screen reader's click on the button from taking that focus. A button outside the `SecretField`,
  or one of a plain `TextField`, has no such cover: after its press the field may take no typing until it is pressed again. The keyboard needs nothing: Tab moves Flutter's focus along with the browser's.
- **A copy** is private and cleared after `clearAfter`, as the table below says, from the shortcuts (Ctrl+C and X, Ctrl+Insert, Shift+Delete, Cmd+C and X), the menu, a screen reader's actions and a browser's own copy. **A cut** takes the text out once the copy is on the clipboard: refused,
  or with the text changed meanwhile, it stays in the field.
- **Dots**: Flutter and caney copy none. The ways of the system's own named below, past both, may copy the password while the field shows dots.
- **The menu** has Cut, Copy, Paste and Select all, and nothing that gives the text to another program (Look Up, Search Web, Share, Android's text actions).
- **Nothing is said in the field** as it copies, nor that a copy stays. An app that wants to say it uses `SecretText`, or a button of its own with `copySecret`.
- **On Android and iOS** the menu has Paste and Select all, using the system menu where iOS supports it. A screen reader still offers Copy and Cut. The field refuses both from shortcuts and screen reader actions. Flutter's clipboard has no way to set Android's `EXTRA_IS_SENSITIVE` mark.
- **Native text input** may copy unmarked from an Android keyboard's Copy or Cut key or an iOS system copy command. Read in `InputConnectionAdaptor.performContextMenuAction` and `FlutterTextInputPlugin`'s `canPerformAction:`, untried on devices.
- **On macOS** the Copy and Cut entries of the stock runner's Edit menu, pressed with the mouse, go to the engine's own text view, as the Services menu does. They may copy unmarked, past caney (read in `FlutterTextInputPlugin.updateTextAndSelection`, untried on macOS). Cmd+C and Cmd+X come to Flutter first. An app that shows such a
  field takes those entries out of `MainMenu.xib`, or has a `PlatformMenuBar` whose entries invoke `CopySelectionTextIntent`.
- **In a browser** the page's own `copy` and `cut` events are taken, in the page and in a window of the app, so that the browser's menu copies a secret too. That menu may have entries a page cannot take out, as a web search for what is selected; Flutter's own menu shows
  only where the app calls `BrowserContextMenu.disableContextMenu()`.
- **On a page that is not secure** (plain http, not this computer's own) the browser has no clipboard for a script: Copy and Cut do nothing, and the field keeps its text.
- **Selected text is not dragged out** of a Flutter field, and Flutter gives a selection to no primary selection (the middle button's paste) of X11 or Wayland: read in its sources, not tried. What a browser on Linux gives it was not tried.

## When the time is up, and when the app closes

| | `clearing` | As the time is up | The app closes first |
| --- | --- | --- | --- |
| Windows, macOS | `onTime` | cleared, whatever is in use; tried again, every 2 seconds at last, when another program holds the clipboard or the screen is locked | cleared before it ends |
| Linux | `onTime` | the app gives it to nobody any more, whatever is in use | cleared before it ends |
| Chrome, Edge | `ifFocused` | cleared if the window it was copied in has not lost the focus since, else it stays | it stays |
| Firefox, Safari | `never` | it stays: they let a page write only just after a press | it stays |

- "Closes" is the person closing the last window or the main one, or leaving the app by the system's menu; the app waits a second for it at most. A person who then answers a `CloseGuard` with staying finds it cleared early. An app that is killed, crashes
  or calls `exit()` clears nothing: on Windows and macOS the secret stays there, on Linux it goes with the app. An app whose `MainWindow.onClosed` is its own calls `clearSecretCopy()` before it ends.
- On Windows the main window of the stock runner ends the app without asking it while another window is open, and so does `exitApplication(AppExitType.required)` always: the secret is cleared as the window is destroyed, or as the engine ends where no such window is left (a debug build is not told of that). If another program holds the clipboard for that tenth of a second, it stays.
- On Wayland a window that comes back from another program is told that the clipboard changed, whether it did or not. The contents are then compared with those there at the press; a change that cannot be ruled out (contents of another kind, or marked as private) refuses the copy.
  So it does when another window takes the keyboard in the first milliseconds after the press, before those contents are read.
- Linux: a desktop that keeps the last copy to give it back when a program ends is told of the clearing by an empty copy, which Wayland takes only while a window of the app is in use: it is made within 2 seconds of one being so.
- Windows: should caney's own clipboard thread fail, the secret is still cleared if the clipboard is certain to be unchanged since; else `place` turns to `stays`.
- **Windows while the screen is locked** refuses every program the clipboard, caney too, and gives it again some time before the session is open. A time that is up then, and a `clearSecretCopy()` called as the screen locks (its answer is false), are tried again until
  they work: the secret is gone within two seconds after the clipboard can be reached again, and what was copied since stays. An app that ends while the screen is locked can clear nothing: the secret is there after the unlock.
- What is left open between the look at whose copy it is and the clearing: nothing on Windows, where both are done with the clipboard held; on macOS two calls that follow each other at once; on Linux a copy of another program that the desktop has not told
  the app of yet; in Chrome and Edge a program that copies in the background, with the page in use, and of which the browser has not told it.
- `clearSecretCopy()` in a browser is true only where the time's own clearing would work: call it, but do not count on it, as the app locks itself.
