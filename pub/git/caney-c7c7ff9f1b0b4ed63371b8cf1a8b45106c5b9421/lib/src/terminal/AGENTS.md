# A terminal

`package:caney/terminal.dart`, not in `caney.dart`: an app that does not import it has nothing of a terminal in its build, and on the web it can be a deferred library
(Dart names no type of a deferred library, so the app's own class for a session outside of it holds bytes). It is drawn with the `xterm2` package, no type of which is in the
API. caney opens no shell and no connection: the app has the bytes.

```dart
class TerminalScreen extends ChangeNotifier {   // what is printed, selected and set; the app keeps it as long as the terminal, drawn or not
  TerminalScreen({
    required void Function(Uint8List bytes) onInput,        // keys, pastes, mouse and answers for the program, in order; nothing while takesInput is false
    void Function(int columns, int rows)? onSize,           // once it has been still for 80 ms, at begin() and as takesInput turns true; null: a line without a size, as a serial one
    int scrollback = 10000, bool takesInput = true, bool windowsHost = false, ProgramCopies programCopies = ProgramCopies.asked,
  });
  void begin();                                             // a program starts: its text goes below, the modes, colours and title of the one before are gone; also for a line that comes back
  void gap();                                               // output was lost, the program goes on: half a sequence is dropped, the modes stay
  void add(List<int> bytes);                                // UTF-8, cut anywhere; keeps all it is given, with no limit of its own: bound it by unread, or use addStream
  int get unread;                                           // characters that wait to be read
  Future<bool> addStream(Stream<List<int>> bytes);          // paused while about a million characters wait; true: read to its end; false: begin(), another or dispose() came first
  bool takesInput;                                          // settable
  ({int columns, int rows})? fixedSize;                     // settable: somebody else's size, 1 to 1000 each; null: the view's
  bool windowsHost;                                         // settable: the program runs under a Windows console
  ProgramCopies programCopies;                              // settable; the person's "Always in this terminal" sets it, and nothing keeps it
  int get columns;  int get rows;  String? get selection;
  String get title;                                         // the program's word, any it likes: show it with whose it is, never bare as a window's or a tab's name
  String text({int? lastLines});                            // with the scrollback; a full-screen program's screen while it runs
  TerminalPaste paste(String text);                         // a command the app offers: asks before lines that would run, adds no Enter; refused while takesInput is false
  void selectAll();  void clear();
  void find();                                              // opens the search field in the view, with what is selected on one line in it
}
enum ProgramCopies { asked, allowed, refused }
enum TerminalPaste { sent, asked, nothing, refused }        // what paste() did; what the person then answers is not told; nothing: no text in it, or a line end alone

class TerminalScreenView extends StatefulWidget {           // one view of a screen at a time
  const TerminalScreenView(TerminalScreen screen, {
    String? label, FocusNode? focusNode, bool autofocus = false,
    bool Function(KeyEvent event)? leaves,                  // the app's own keys: (event) => shortcuts.specOf(event) != null
    bool controlVPastes = true,                             // false: Ctrl+V is the program's; Ctrl+Shift+V pastes
    bool asksBeforeLines = true, VoidCallback? onAsksNoMore, // "Paste, and do not ask again" is offered where onAsksNoMore is given
    double fontSize = 13, ValueChanged<double>? onFontSize, // the person wants another, 6 to 40: the app sets fontSize and keeps it; null: no keys and no entries for it
    ShellMenuItems? menu,                                   // the app's entries, after the terminal's own
    bool? keyRow,                                           // Esc, Tab, Ctrl, Alt, arrows and Paste under it; null: while a phone's keyboard is up
  });
}
class TerminalLook extends ThemeExtension<TerminalLook> {   // dark where the theme has none
  const TerminalLook({String fontFamily, List<String> fontFamilyFallback, required Color background, foreground, cursor, selection, required List<Color> colors /* 16 */});
  static const TerminalLook dark, light;
  static TerminalLook of(BuildContext context);
}
```

```dart
final screen = TerminalScreen(
  takesInput: false,
  onInput: (bytes) => remote.write(bytes),                  // not remote.write: another remote may have come since
  onSize: (columns, rows) => remote.resize(columns, rows),
);
Future<void> run() async {                                  // each time a program starts, also while the one before still prints
  screen..begin()..takesInput = true;
  try {
    if (!await screen.addStream(remote.output)) return;     // another began, or the screen is gone: it is no longer this one's
    ended = 'It ended.';
  } on Object catch (error) {                               // the stream's own error: the line is down
    ended = 'The connection was lost.';
  }
  screen.takesInput = false;                                // how it ended is the app's to say, below the view
}
```

## Rules

- **Keys.** All are the program's but these: what `leaves` says is the app's, which goes to the widgets above and not to the program; copy (Ctrl+Shift+C, Ctrl+Insert, Cmd+C), paste
  (Ctrl+V, Ctrl+Shift+V, Shift+Insert, Cmd+V), select all (Ctrl+Shift+A, Cmd+A), find (Ctrl+Shift+F, Cmd+F); with `onFontSize` Ctrl or Cmd with `+`, `-` and `0` (13); Shift with Page Up,
  Page Down, Home and End, which scroll where no full-screen program runs; and the menu key. Tab and Shift+F10 are the program's; Ctrl+Alt+Shift+Escape moves the focus out.
- **Ctrl+C** copies what is selected on Windows and clears it, so the next one interrupts. Elsewhere it always interrupts.
- **The search** is for text as it stands, capitals or not. It starts at the newest match in view; Enter and Up go to older ones, Shift+Enter and Down to newer ones. It draws the newest
  1000. Escape ends it and leaves the match selected: the menu then copies it, or opens it where it is a link.
- **Links**, those a program marks and `http(s)` addresses in the text, open by Ctrl (Cmd) and a press or from the menu. Its address is shown while the pointer is on one (six lines of it), since the
  text can say another. Only `http` and `https` open, and none with a user name in it; of others the address can be copied.
- **A paste** has one Enter for a line end, no colours, and a blank for any other control character: what is asked about is that text, and that is sent. Where the program has asked for marked pastes (most Unix shells) it goes in whole. Where it has not, each line
  would run as it arrives: a strip over the terminal shows them all and asks. `asksBeforeLines: false` is for the person's own paste alone; `paste()` always asks. Lines that a phone's keyboard
  types at once are asked about as well. Output can turn marked pastes on by itself, and then lines go in unasked: what is pasted still has no control character in it.
- **A single line** goes in without the Enter at its end, which is the person's, where the program has not asked for marked pastes; `paste('\n')` is `nothing`.
- **What is typed while the clipboard is read** goes out after the paste. After a second it goes out alone, and the paste is given up and that said: it never stands in the middle of a typed
  line. A paste for a program is not given to the next one. A key held repeats in the program only where its press went there.
- **On a phone** the row's Ctrl and Alt go with the next key, and pressed twice they stay until pressed again. A finger held selects, and the menu opens as it lifts.
- **A screen reader** has a text field with the `label` and the line of the cursor, each line in view, and what was printed, half a second after it has stopped: the last 20 lines, and
  how many came before. It is told nothing of what is typed, of a terminal without the keyboard, or of what a full-screen program draws.
- **What a program prints is not trusted.** It cannot read the clipboard, change the size, lock the keyboard or do more at once than fills the screen. What it asks the terminal is
  answered from a list of fixed forms (what the terminal is, the cursor's place, modes, colours, sizes, settings), with nothing in them that it chose but the number of a mode or a
  colour; anything else is not answered. What it wants to copy is shown and asked about; after the second "Don't" in a row it is not asked again before `begin()`, or before the app sets `programCopies` again.
- **"Always in this terminal"** holds for each program after this one too: a terminal to another host is another `TerminalScreen`.
- **`TERM`** is `xterm-256color`. Not there: pictures (sixel, kitty's, iTerm2's), reading the clipboard, a program's change of the size, reports of the title or of what is on the screen.
- **What the strip asks** is shown whole: every line with its number (left out in a narrow pane), scrolled where there are many (Up, Down, Page Up, Page Down), a long one wrapped. Characters that are not seen
  or turn the reading order are drawn as their numbers, `<202e>`. A question the person did not just cause, or that took the place of another, takes no yes for its first 700 ms, from a press,
  a key or a screen reader; "Don't" counts at once. What is copied or pasted is what was shown;
  a pane with no room for a line of it, or for eight letters beside each other, takes no yes.
- **A screen that takes no input** (looking on, a run played again from a record) sends nothing, answers nothing, tells no size and asks nothing. Copy, select all, find, scrolling and the menu
  stay the terminal's; the keys that would be typed go to the app.
- **After a program that ended badly**, the menu's "Reset the terminal" puts modes and colours back; the text stays, and nothing is sent.
- **`windowsHost: false`** is also for a host that is not known. Lost then: lines that fill the width, which a Windows console pads, are copied as one line with their blanks.
- **Output faster than it can be read** is read in turns of about 4 ms, and keys are heard and frames drawn between two of them. `addStream` pauses its stream meanwhile; `add` keeps what it is given.
- **Colours of your own.** The text is drawn as the program asks, whatever is behind it: nothing here raises a contrast. In `TerminalLook.light` the default text reads on every colour but the two blacks (0 and 8); see to the same in a look you make.
- **A font.** A browser page has no monospace face: start it with `caneyStart({ monospace: true })` ([FONTS.md](../../../tool/web/FONTS.md)), or bundle one and name it in `TerminalLook`; else letters stand in cells of the widest. A debug build says so once.
- **In a browser** Ctrl+W, Ctrl+T and Ctrl+N are the browser's and close or open tabs: put a `CloseGuard` around a terminal with a program in it.
- `dispose` the screen when its tab goes: it holds the whole scrollback.
