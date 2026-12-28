# A remote: arrows and OK alone

`ShellReach(steering: Steering.arrows)`, said through a `ShellReachScope` ([AGENTS.md](AGENTS.md), "A screen across the room"), is a remote or a pad: four arrows, OK and Back, no pointer and no Tab.
Everything here is with it.

## Keys and fields

- The scope brings a remote's keys: the arrows move the focus, `select` and a pad's A press. Flutter has them everywhere but in a browser, where the arrows scroll.
- What has the focus is marked while keys are in use, and not after a touch ([AGENTS.md](AGENTS.md), `ring`): caney's pieces by the ring, Flutter's buttons and `Switch` by one as wide, which the scope adds to the
  theme it finds, an option of a `SegmentedChoice` by being filled with the look's `focus` colour (the accent where the look gives none, as is every ring here) (a `Theme` of the app's own further down, or a `side` in a button's own style, is as it says), and its other widgets by their theme's focused state. On a screen that is touched nothing is marked before the first key, and nothing again after the next touch;
  where Flutter starts as for keys (a computer with a mouse) the marks are there from the start. For this, while a scope with arrows is there, such a key sets `FocusManager.highlightStrategy` to
  `alwaysTraditional`, and a touch or a stylus, or the last scope's going, sets it back: on Android Flutter takes a key that comes from no device (one sent by `adb`, for instance) for an on-screen
  keyboard's, and would mark nothing.
- **The first key after a touch, and the first on a screen not yet keyed, only marks the focus** when it is an OK or an arrow: it presses nothing and moves nothing, however long it is held,
  since nobody steers from a place they do not see. A screen is not yet keyed while Flutter's `FocusManager.highlightMode` says touch and no key has come; a modifier is no key here. The key after it
  acts. A letter ends this too, and a mouse press or a hover never begins it. An app that sets `highlightStrategy` itself has this one key taken and no more.
  Where nothing has the focus, the first arrow comes to something and marks it. Tab acts at once.
- **A key is never taken from a text field, a terminal, or a focus of the app's own that handles keys** (its node has `onKeyEvent`, as that of a `Focus(onKeyEvent:)` has): their first key acts,
  after a touch and at the start too. caney's rows, links and plots are marked first, as a button is. The button of `ShortcutSettings` that records is a button at rest, and keeps its keys while
  it records.
- The scope answers `DirectionalFocusIntent` itself, so an app's own action for it set above the scope is not asked. With a pointer it is, as anywhere.
- Every text field below the scope, the app's own too, is as a button is when an arrow comes to it: no keyboard comes onto the screen, and each arrow goes on. OK, or a letter of a keyboard, begins to
  type; then left and right are the caret's, up and down leave (in several lines at the text's start and end), and a held key stays. When the keyboard on the screen is closed the field is as it was.
  A press, Tab and `autofocus` open the keyboard at once, and so does a field that has the focus again after a dialog closed. In a browser the page's own field has the focus as soon as the app's has
  it, and whether a keyboard comes is the browser's.

## A shell

- The parts of a `ShellFrame` are left at their edges. The first arrow, while nothing has the focus, comes to the section: to the row that is chosen (`ItemTable.current`, `ItemTree.selected`), else
  to the first thing in it. The arrow to a line's end goes from the rail into the section or the open panel beside it, whichever had the focus last, and in a `ListDetail` from the list to the detail
  beside it; the one to its start goes back to the row, then to what of the rail is beside it. Up from a section comes to what is over it. A held arrow stays within its part, and where nothing lies
  that way the focus stays.
- A divider takes no focus, so a size stays as it is there.
- Where the focus is left on what is no longer seen (a kept panel behind another section, a panel the app closed), the next arrow begins in the section that is seen. OK,
  Enter and the space bar do the same and press nothing, with a pointer too; where no frame is around, the next one is for the app's own shortcuts.
- Under a drawer, a sheet, a menu, a dialog or a page over the whole app nothing is come to.
- A section with nothing in it to press sends the first arrow to the rail. Where the app itself switches to such a section while another had the focus, the arrows go on from where the section lies:
  Down reaches the status bar.
- The rail of icons alone opens to its labels while the keys are in it, over the section, whose width does not change. One the person folded (`railLabelled` false) stays as it is, and so does one
  with names under its icons (`railNames`).

## Rows

The rows of `ItemTable` and `ItemTree` reach everything in them without Tab. The arrow to the row's end goes to its controls (a table's checkbox first) and along them, in a tree after it opened the
item; the one to its start comes back, in a tree then closes and goes to the parent. Up and down on a control go to the next row. OK (Enter, a remote's `select`, a pad's A) opens or chooses, and
selects where a table's rows only select. Where rows have a `menu`, a held OK opens it, and a short one acts as the key comes up. An arrow the rows have no use for (at the first and last row, at a
row's start and end) is left unhandled for what is around them; a held one is not, so it stops at the edge.

## What has a use of its own for arrows

- A plot, a grid and a terminal rest when the focus comes to them: every arrow goes on, a grid and a position show no readout, and a terminal opens no keyboard on the screen. OK takes hold, and the
  arrows are its own; OK again lets go, and so does leaving it. In a terminal Enter is the program's, so a remote's `select` or a pad's A lets go, and so does closing the keyboard. A terminal with
  `autofocus` is held from the start.
- Left and right move a `Slider` and an end of a `RangeSlider`. Up and down go on past them, through a range from one end to the other, and change nothing.
- All four arrows go past a radio of a `RadioGroup`, and OK chooses it.
- What is disabled takes no focus.

## Text

Text is scrolled by arrows, a third of what is seen at a time: around what has the focus where nothing more lies that way, or only far off; beside it where the text has nothing in it to press; and in
a section of text alone, which takes the focus itself. A `PageView` is not turned.

## On Android

The system draws a frame of its own around the whole Flutter view at the first key. `<item name="android:defaultFocusHighlightEnabled">false</item>` in `NormalTheme` (`values/styles.xml` and
`values-night/styles.xml`) takes it away; `caney create` writes it.

## Known limits

- In an `Autocomplete` with its options open and in a `DropdownMenu` on a desktop system, up and down are the options', and it is Enter that chooses, not `select`.
- An `AppLink` opens by Enter, and not by a remote's `select` or a pad's A.
- A field the app gave the focus to is typed into, so left and right stay in it until its keyboard is closed.
- With two `ShellFrame`s side by side, Right never goes from the first to the second.
