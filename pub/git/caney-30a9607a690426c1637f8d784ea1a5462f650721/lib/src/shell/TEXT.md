# Text that can be selected and copied

`package:caney/shell.dart` (also in `caney.dart`): the text of what caney shows can be selected and copied, and an app says where not.

```dart
class SelectableTextArea extends StatelessWidget {             // the same for what is outside caney's parts
  const SelectableTextArea({required Widget child});
}
// Off for a whole part, each true by default:
ShellFrame(selectableText:), AppSection(selectableText:), ShellPanel(selectableText:), showShellDialog(selectableText:), ItemTree(selectableText:)
```

The part costs what Flutter's own `SelectionArea` costs, for each text on the screen; a long list that is scrolled much may take `selectableText: false`.

## Where

- **Each part by itself**: a drag and Ctrl+A (Cmd+A) stay in the part the person is in. The parts are a section's `main` and its `side`; each `ShellPanel`, beside, as a sheet, full and in its own window;
  a `showShellDialog` and its phone sheet (title and body); a `ListDetail`'s list and its detail; the frame's `topBar`, its `strips` together, `dock` and `statusBar`; and, where they are in none of those,
  `EmptyState`, `SettingsGroup`, `ItemTable`, `ItemTree`, a notice and the sign-in screen's words. There is one selection in a window: starting one clears the last.
- **What is not one of them is the app's to wrap** in a `SelectableTextArea`: a route it pushes, a window's `builder`, the frame's `over`, `railHead`, `railFoot`. Below the app's `Navigator`: above it
  one selection runs over a dialog and the page under it. It needs an `Overlay` and `MaterialLocalizations` above it, and draws `child` alone without. Inside a part, or inside a `SelectionArea` of the app's, it does
  nothing: a selection of the app's own, a `SelectableText` too, works inside a part as it does anywhere.
- **Not here**: `SelectionContainer.disabled` around a widget; `selectableText: false` for a whole part. A `ShellFrame` with it false has no selection in anything it draws, whatever its parts say, and in its
  panels' windows. A dialog is the app's `Navigator`'s and says for itself.
- **Never selected**: the labels of caney's controls (the rail, the phone bar, tool buttons and their menus, tab strips, panel bars, `SegmentedChoice`, the palette, a dialog's actions, a notice's action, the
  dividers, the looks of `AppearanceSettings`), an `AppSymbol` that is letters, a `SecretText`'s value, hidden or shown ([SECRETS.md](../files/SECRETS.md)), and what is over a `PictureSurface`, a `TerminalScreenView`, a plot, `SystemKeysArea`, `PointerPictureArea` and
  `PointerLockArea`. A `TerminalScreenView` has a selection of its own.
- **Out of sight** is neither selected nor copied: what is offstage, on a page under another, in a child of an `IndexedStack` that is not shown, hidden by `Visibility`, at no opacity, and the
  entries of a menu that is open.
- **With `Steering.arrows`** a new part begins without selection ([ARROWS.md](ARROWS.md)). An existing area stays when steering changes, and with `Steering.automatic` it is always there.
  A table that began with arrows loses its rows' state the first time it turns to pointer.

## The hand

- **Every press, hold and drag does what it does with `selectableText: false`**, but for two: a mouse's drag that starts on words, which selects them, and a finger held on words that nothing else takes,
  which selects one. A button, a checkbox, a row or a card takes its press and its held press, a canvas its drag from the start, and a detector of the app's around caney its taps.
- **By mouse**: a drag over the words of a row or a card selects them and opens nothing; a press on it that slips less than 18 pixels opens it. A double click on words takes the word. What is carried,
  panned or zoomed by itself (a `Draggable`, a `GestureDetector` with `onPan...` or `onScale...`, an `InteractiveViewer`) keeps a drag and a held finger that start on its words.
- **By finger** a held press on words selects one, with handles that widen it and a menu; a tap elsewhere lets it go, and moves no focus, so a keyboard that is open stays. A finger's drag selects
  nothing: it is the drag of what is around.
- **The right button** opens the menu as it comes up, over words or with something selected, and not where a `MenuArea` or a detector of the app's wants that button.
- The pointer is a text caret over words, and a row's, a card's or a button's own over those.

## The keys

- A part is no stop for Tab or the arrows and never takes the focus as something opens: a form's first field keeps it, and `FocusScope.nextFocus` goes to a field. A `SelectableText` or a `SelectionArea` of the app's own does
  take it, so above a form (a page or a dialog) `FocusScope.of(context).nextFocus()` gives the keyboard to that text and what is typed goes nowhere: leave them out of a form, or give the first field a `FocusNode`
  and ask it for the focus.
- A mouse's press or drag on words, and a held finger's selection, move the keyboard into the part, from a field elsewhere too, as in a browser. A press on nothing, a button or a row does with the
  focus what it does without all this. A table's and a
  tree's keys are theirs after a drag over their words. The app's shortcuts, the frame's and `PanelFocus` work as before.
- **Ctrl+C** (Cmd+C; Ctrl+Insert too, off a Mac) copies what is selected. With nothing selected it goes on to whoever else wants it; in a field it is the field's, in a terminal the terminal's. A table that
  selects rows keeps Ctrl+A.

## What is copied

The words as they stand: a line for each line and for each row of a table or a list, a tab between what stands apart on one line (a table's cells, a setting's name and value). No icon, and none of what only a
screen reader is told. The Markdown reader's text is copied so in an app's own `SelectionArea` too ([../markdown/AGENTS.md](../markdown/AGENTS.md)). A `SelectionContainer` of the app's that says other words than it shows is copied as it says.

## The menu of a right press

- **A desktop app**: Flutter's own menu, with Copy, where no `MenuArea` is, in the theme of the words (under a `LookSideOf`, its side's).
- **A browser**: its own menu, in the page and in each window. It has Copy for words that are selected already; a right press with nothing selected offers none. A `MenuArea` opens its menu alone.

## Known limits

- **Where more than one wants a press on words**, Flutter settles it as the button or the finger comes up: an `onTapDown` of the app's there comes then, or after 100 ms, not at once.
- **A detector of the app's around a part** with a tap: a double click on words takes no word (the detector has both clicks), and a finger held on words selects, so that it hears no tap. One with a
  long press of Flutter's own length keeps it; a long press more than 50 ms longer than that loses to the selection.
- **A list of plain words under a finger** starts to scroll a little later when the finger comes down on words than when it comes down on empty room.
- **A sideways drag of the app's on words** (`onHorizontalDrag...`) gets only the end of a finger's drag, and none once the finger has rested there, which selects the word. Where the drag matters, make it
  `onPan...`, or put `SelectionContainer.disabled` around its words.
- **A tap of the app's around a part** is not heard from a mouse that slides a few pixels on words while pressed (that is a drag, as in a browser), nor from a finger held on words. Where the tap matters more
  than the words, `selectableText: false`.
- **A viewer around a part** that zooms (an `InteractiveViewer`) gets less of a pinch over words, and none once a finger has rested on them. Put the `SelectableTextArea` around the viewer, or leave the words
  in it unselectable.
- **A menu the app opens from a `Listener`** on a right press has no say in who gets the press, so over words the part's menu opens too. Put `selectableText: false` there, or open the menu from a
  `GestureDetector` (`onSecondaryTapUp`) or a `MenuArea`.
- A `SelectableTextArea` inside something that is pressed (a card that opens) takes a drag and a held press on its words. Put the area around the card.
- A `CommandLine` and a `SelectableText` keep a selection of their own, which a drag from outside does not enter.
- Text that a widget paints itself (a `CustomPaint`, a plot's labels) is no text to a selection.
- A list that builds its rows as they are seen copies the rows that are built: a selection by Ctrl+A does not reach the rest. A selected row stays built while it is selected (Flutter's own).
- The part reads how Flutter's `SelectableRegion` is built. With a Flutter whose region is built another way, its text is drawn and cannot be selected, and debug says so once.
