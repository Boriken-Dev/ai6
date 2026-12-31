# Differences

`package:caney/diff.dart`, **not** in `caney.dart`: it brings the code lexer. It exports `package:caney_core/diff.dart`
(`compareTexts`, `readDiff`, `changedParts`, `TextDiff`, `DiffLine`, `DiffLimits`: [the page](../../../packages/caney_core/AGENTS.md))
and `DiffView`. A program without Flutter depends on `caney_core` alone.

```dart
class DiffView extends StatefulWidget {
  const DiffView({required TextDiff diff, String? path, String? label, bool wrap = true, int? contextLines = 3,
      TextStyle? style, void Function(DiffLine line)? onLine,
      String? Function(DiffLine line)? marks,
      FindController? find});                                      // a page: scrolls itself, needs a bounded height
  const DiffView.inline({..., double maxHeight = 400, bool counts = true});   // a chat, a card: as high as its lines, up to that; counts: how many were added and removed, above them
}
```

```dart
DiffView(diff: compareTexts(before, after), path: 'lib/a.dart')    // path: the language of the colours
DiffView.inline(diff: readDiff(output))                            // the diff names its files itself
```

- **Keep the `TextDiff`.** Compare or read where the texts change, not in a `build`: a new object is a new difference, which
  opens at its top, with its runs folded and inline at `maxHeight`. Texts larger than the default `DiffLimits` are compared
  off the UI thread, with limits of the app's.
- **One column.** A change is its removed lines and then its added ones. There is no side by side view.
- **What is drawn.** The old and the new number, `+` or `-`, the line with what hides in it shown (`showHidden`), the changed
  words of a paired line on a stronger ground and underlined, code colours by the file's name (of the diff, else `path`; none
  for a language nobody knows), and under a line `only spaces differ`, `only the line ending differs: CRLF to LF`,
  `no newline at the end`, or, where a patch's counts are wrong, `the part's header counts wrong: read no further`. A tab is
  four wide.
- **A file's name** says `renamed to` or `copied to` only where the diff does; two different names otherwise are `a → b`.
- **Unchanged runs** are folded to `contextLines` at each side of a change, as `12 lines the same`, a button that opens them.
  A run of one line stays. `null` folds nothing. A `gap` of a unified diff says how many lines are not in it: those cannot be
  opened.
- **Said in words**, not drawn: `No differences`; a text too large to compare (`DiffLimit.tooLarge`); `rough` and `cut` above
  the lines. A line over 4,000 code units (500 inline) is drawn up to there, with how many are left out.
- **As a page** only the rows in view are built. The bar says how many changes there are and which one is shown, with buttons
  for the previous and the next. Once the person has scrolled away, the next and the previous are from what is in view.
- **Inline** it has no scroll of its own up and down. Past `maxHeight` logical pixels the lines are cut off, over one button,
  `Show more`, that doubles the height at each press. Only the rows that can fit are built.
- **Long lines** wrap. With `wrap: false` they scroll sideways and the numbers and signs stay in sight.
- **Search** (a page): `find`, the `FindController` of `viewers.dart`, given to a `FindBar`, searches the lines; a match in a folded run opens it.
  `Enter` in the bar goes to the next match and presses no line. With `onLine` the lines' focus goes along: closing the bar leaves the view at the match, and the next `Enter` presses it.
- **Copying** a selection gives the lines as drawn, without numbers, signs or notes, one per line. **It is not always the
  text**: a hidden character is copied as `<U+200B>`, a line over the length drawn is copied short with nothing to mark it,
  and in a page a selection holds what is built, so a select all of a long one is not all of it. Offer the text itself by a
  button of the app's (`CopyButton`).
- **Keys** (a page without `onLine`, the focus in the lines): `n` and `p`, `F7` and `Shift+F7` for the next and the previous change; arrows,
  page keys, `Home` and `End` scroll; with `wrap: false` left and right scroll sideways, and with `wrap` they are for what is
  beside the view. A remote's `OK` is the next change, round again after the last.
- **With `Steering.arrows`** the lines have the focus where nothing else has. Up and Down stop at a fold in view, as at a
  button; `OK` opens it. An arrow with nowhere left to go in them goes on to the controls around. `Enter` is then `OK` too.
- **Right to left**: code and its numbers stay left to right; the words around them are in the app's direction.
- **A screen reader** hears `Added, line 3: ...`, `Removed, line 2: ...` or `Line 4: ...` with the line's notes.
- **Colours** are `LookTokens`'s: a wash of `success` and `danger` over `surface`, and every foreground moved as far as it takes
  to read on it, 4.5:1, or 7:1 in a look whose `muted` reads so on `surface`.
- **Words** are `ShellWords`' `diff` members, in English and Spanish.

## Lines that can be pressed, and marks

```dart
DiffView(
  diff: diff,                                   // kept: a new one in each build loses the place
  onLine: (line) => comment(line.file?.text ?? path, line),   // line.newNumber ?? line.oldNumber, line.kind, line.text
  marks: (line) => switch (notes[line]) { final n? => '$n comments', null => null },
)
```

- **`onLine`** is told an added, removed or kept line; no other row. Null: no line is a button, has a cursor or takes the
  focus. **A line's file** is `line.file`, the `file` line it is under (`line.file?.text` is its name); null in what
  `compareTexts` gives and in a diff without names, where the app names the file itself.
- **A pointer** presses anywhere on the line, gutter and the room after the text too, with a faint wash under it. A mouse
  that moves more than 4 pixels selects instead, and so does a finger that is held. **A press that comes while text of the
  lines is selected ends the selection and presses nothing.**
- **`marks`** says which lines of code carry something of the app's: null for none, else what a screen reader and the
  tooltip say. It is drawn as a bookmark in the gutter, in the room beside the sign, so the code does not move. It is asked
  as the line is built: after a change of the app's, build the `DiffView` again (`setState`). With `onLine`, a line with no
  mark shows a circled `+` there under the pointer or the keys.
- **Keys.** The lines are one stop of Tab, a page's and a chat's alike. Tab comes to the line it was at last, else the
  first in view (in a chat that has none yet, the difference's first line). Up and Down go from line to line, and stop at
  a fold in view; the line is scrolled into view, and one higher than the view is read through first. `Enter`, `Space`
  or `OK` press; a line scrolled out of sight is brought back, not pressed. Folds are stops of Tab of their own.
- **In a page** `n`, `p`, `F7`, the page keys, `Home` and `End` work as without `onLine`, and the lines' focus goes along:
  to the change, the first or last line, or one that is in view. `OK` presses the line and is not the next change.
- **A remote** (`Steering.arrows`): the same Up and Down; past the first and the last an arrow leaves the view.
- **After a dialog** that the press opened, the focus is on that line again.
- **A screen reader** hears each line as a button, its notes and its mark in the label.
- Tests: `test/diff_view_test.dart`; the comparing and the reading in `packages/caney_core/test/diff_test.dart`.
