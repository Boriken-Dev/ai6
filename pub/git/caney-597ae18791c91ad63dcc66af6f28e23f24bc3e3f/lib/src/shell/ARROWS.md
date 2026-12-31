# A remote: arrows and OK alone

`ShellReach(steering: Steering.arrows)`, said through a `ShellReachScope` ([AGENTS.md](AGENTS.md), "A screen across the room"), is a remote or a pad: four arrows, OK and Back, no pointer and no Tab.
Everything here is with it.

## Where the app cannot know: `Steering.automatic`

For a television reached by a cable, or a desktop with a remote: `ShellReach(steering: Steering.automatic)`, or
`const ShellReach.television().copyWith(steering: Steering.automatic)`.

- It is the pointer's until an arrow or a key that only a remote or a pad has, and `Steering.arrows` from then on, until a mouse moves or a pointer comes down (a mouse that rests is nothing).
  Scrolling with a wheel or trackpad leaves it as it is. `ShellReach.of` answers the one in force, never `automatic`. Every scope that says it turns together, a window's too, and a new screen with none begins as the pointer's.
  A key turns it only where the focus is below a scope that says `automatic`, or where nothing has the focus. A window that
  never asked keeps its keys while something in it has the focus; while nothing in it has, an arrow or OK there is taken too.
- The keys only a remote or a pad has: OK (`select`), a pad's buttons, channel up and down, the guide, info and settings keys, the coloured ones, and the others of a remote that Flutter names (the
  list is in `turning.dart`). Play, pause and the volume are on keyboards too, so they are not. Some keyboards type two of them on Android: `select` (the number pad's 5 with Num Lock off) and
  `settings` (a keyboard's settings key). Either turns it there as a remote's would, and a mouse or a touch turns it back.
- OK, a pad's A or an arrow that turns it only marks the focus, held or not: it presses nothing and moves nothing. Where nothing has the focus, an arrow comes to something and marks it. A pad's
  other buttons and a remote's other keys turn it and keep their use.
- **Where the app or a terminal has a use for a key** (at a `Focus(onKeyEvent:)` of the app's that itself has focus, a terminal, a text field, a divider of a `SplitPane`), a key that only a remote
  or a pad has turns it and is theirs, down, repeats and up: nothing is taken. So an app that draws its home itself opens dialogs from it that come up marked, where the first arrow moves and the first
  OK presses. When such an OK has moved the focus, as by opening a dialog, the rest of that press (its repeats and its up) is heard by nobody.
  An arrow turns nothing there, since a keyboard has it too. A `PictureList` with `walk: false` claims these keys throughout its focus scope.
- An unmodified arrow bound by `ShortcutTable.handler` acts; where its action moves the focus, it turns the steering to arrows and marks what has the focus, so the OK after it presses. One whose
  action answers false does the same where the focus has a way to go. Where the focus does not move it turns nothing (a player's volume on a desktop). Arrows an app handles without `handler`, or
  with a modifier, turn nothing.
- On Android, up and down in a single-line text field where neither the field nor what is around it has a use for them (an `Autocomplete` with its options open, a `walk: false` list of a
  `PictureFrame`, the app's own binding have) turn the steering and leave the field, as once arrows are in force. Where nothing lies that way, nothing turns and the key is the field's. Left and
  right stay the field's. On other systems up and down stay the field's too: a desktop keyboard has Tab to leave a field and uses them in one line to move the caret to its ends, and iOS has touch
  or a keyboard with Tab rather than a remote without one.
- An arrow bound by a `CallbackShortcuts` between the focused widget and the scope's arrow handler stays with that binding and turns nothing. Enter, Tab, Space, letters and arrows with Shift,
  Ctrl, Alt or Meta leave it as it is.
- A field that had the focus by arrows is typed into again after a mouse, and not after a touch, which would raise the keyboard on the screen over what was touched.
- **What looks different, and nothing moves**: the focus ring comes to Flutter's buttons and switches and to a terminal (painted, no room of its own); a `ShellFrame`'s rail of icons opens to its
  names over the section while the keys are in it, and the section stays as wide as it is; a look or a mode changes without fading. `margin`, `text` and `ring` are what was said whichever is in
  force. Text stays selectable, and a selection stays, while arrows are in force, since taking the areas away would take down what is in them; a selection is only made with a pointer.
- An app's test walks it with `walkWithArrows`: its first arrow turns it.

## Keys and fields

- The scope brings a remote's keys: the arrows move the focus, `select` and a pad's A press. Flutter has them everywhere but in a browser, where the arrows scroll.
- **A held OK (`select`, Enter, a pad's A) presses once where arrows steer** (both `Steering.arrows` and `Steering.automatic` once turned): its repeats reach nothing unless something below has a
  use for them (a text field's Enter, `ShortcutSpec(repeats: true)`, a widget with keys of its own, or the held OK that opens a row's menu). Once the press has moved the focus they reach nothing
  at all, so a held key of `repeats: true` stops there. A pointer's desktop stays as Flutter has it.
- What has the focus is marked while keys are in use, and not after a touch ([AGENTS.md](AGENTS.md), `ring`): caney's pieces by the ring, Flutter's buttons and `Switch` by one as wide, which the scope adds to the
  theme it finds, an option of a `SegmentedChoice` by being filled with the look's `focus` colour (the accent where the look gives none, as is every ring here) (a `Theme` of the app's own further down, or a `side` in a button's own style, is as it says), and its other widgets by their theme's focused state.
  With `Steering.arrows` the focus is marked from the start, before any key: the first OK presses and the first arrow moves. For this `FocusManager.highlightStrategy` is set to
  `alwaysTraditional` as the first such scope comes, and again at a remote's key after a touch; a touch or a stylus, or the last scope's going, puts back what it was. What the app sets meanwhile
  stays. Without it, on Android Flutter takes a key that comes from no device (one sent by `adb` or over HDMI, for instance) for an on-screen keyboard's, and marks nothing.
- **After a touch, the first OK or arrow only marks the focus**: it presses nothing and moves nothing, however long it is held, since nobody steers from a place they do not see. The key after it
  acts. A letter ends this too, and a mouse press or a hover never begins it. Where nothing has the focus, the first arrow comes to something and marks it. Tab acts at once.
- **A key is never taken from a text field, a terminal, or a focus of the app's own that handles keys** (its node has `onKeyEvent`, as that of a `Focus(onKeyEvent:)` has): their first key acts,
  after a touch too. caney's rows, links and plots are marked first after a touch, as a button is. The button of `ShortcutSettings` that records is a button at rest, and keeps its keys while
  it records.
- Where such a focus has a remote's or a pad's OK and that press moves the focus, as by opening a dialog, the rest of it (its repeats and its up) is heard by nobody: a held OK presses nothing there.
- The scope answers `DirectionalFocusIntent` itself, so an app's own action for it set above the scope is not asked. With a pointer it is, as anywhere.
- Every text field below the scope, the app's own too, is as a button is when an arrow comes to it: no keyboard comes onto the screen, and each arrow goes on. OK, or a letter of a keyboard, begins to
  type; then left and right are the caret's, up and down leave (in several lines at the text's start and end), and a held key stays. When the keyboard on the screen is closed the field is as it was.
  A press, Tab and `autofocus` open the keyboard at once, and so does a field that has the focus again after a dialog closed (but see [the first focus](#the-first-focus-firstfocus), where an `autofocus` rests).
  In a browser the page's own field has the focus as soon as the app's has it, and whether a keyboard comes is the browser's.

## The first focus: `FirstFocus`

```dart
FirstFocus({required Widget child})        // package:caney/shell.dart
FirstFocus.here({required Widget child})   // marks the control the enclosing FirstFocus begins at, without Flutter's autofocus
```

caney opens a page with the focus on nothing, where OK does nothing and nothing shows where the person is. Where arrows steer, `FirstFocus` gives a control in `child` the focus: as it appears, and as
what had the focus in it is taken down, disabled or put out of sight (`Offstage`, `Visibility`, `ExcludeFocus`), to what takes its place. With a pointer or a keyboard it does nothing. With
`Steering.automatic` nothing is moved until the steering has turned to arrows.

```dart
// The question takes the terminal's place, and OK answers it.
FirstFocus(child: question == null ? TerminalScreenView(screen, autofocus: true) : QuestionView(question))
```

- **Which control**: the first stop in a `FirstFocus.here`, which comes before an `autofocus` in the same `FirstFocus`; else the one with `autofocus`; else, of those in view, rows one of which is chosen, else the first in reading order. One scrolled away is taken only where none is seen.
  In a `ChoiceStrip` or a `SegmentedChoice` it is the chosen option, unless another asked by `autofocus`.
  Prefer `FirstFocus.here` over `autofocus` inside a `FocusScope` of its own (such as a `ShellFrame` section or a `ListDetail` pane), so nothing is taken from a control beside it.
- **A text field rests**, one with `FirstFocus.here` or `autofocus` too: no keyboard comes until OK, so a form needs no other code for a television. **To have a field typed into at once** (a search page), leave
  `FirstFocus` off it, or give the field the focus yourself (`focusNode.requestFocus()` after the first frame, in place of `autofocus`): what the app asks for in that frame stands. A terminal with
  `FirstFocus.here` or `autofocus` is held from the start, as anywhere.
- **Nothing is taken from anybody**: not from a control or a `Focus` with keys of its own beside it, a control of another window, a dialog or a menu over it, or a `PictureList`; a
  `PictureFrame` in it begins where the frame says. A `Focus` around it is no such thing: keys reach it from a control below all the same.
- **What had the focus in it goes**: Flutter puts the focus back on what had it before, somewhere else on the page perhaps; `FirstFocus` takes it from there for what takes the place, also what comes
  later (a spinner, then buttons). That ends as soon as anything happens there: a key, a press, text typed, or any other change of focus, the app's own too. While the focus is elsewhere, nothing
  moves. Under a dialog it waits for the dialog to close.
- **One `FirstFocus` within another** decides for what is in it; with nothing there to give the focus to, the one around it does.
- **A kept section or panel** that is hidden forgets what had the focus in it: shown again, it takes the focus only where nobody has it.
- **Put it around the place whose content changes**, not around each content: one that is new knows nothing of what had the focus before it, and takes it only from nobody.
- **What is drawn over something that stays** (an end over a terminal) takes nothing from it: keep what is covered out of the focus (`ExcludeFocus`), with `FirstFocus` around both.
- `ShellDialog` and `EmptyState` have one of their own, so a dialog opens marked and a place with nothing to show has its first action under OK. A dialog that removes something gives the button that
  keeps it `autofocus`, as `confirmRemoval` does: the first in reading order may be the body's, or the one that removes.

## Channel keys and a notice over the picture

Keep the table and notice queue in the screen's state and dispose of the queue with the screen. Put the `Focus` inside the reach scope and around the picture and its controls; where a control
under it takes the focus, give it `canRequestFocus: false` and `skipTraversal: true` instead of `autofocus`. The action
returns false at the last channel so the key can go on. The television or browser must deliver the key to Flutter. Page Up gives a keyboard the same action.

With `Steering.automatic`, give `Focus` what `handler` returns, not a function around it: caney then knows which arrows the app has
([what they turn](#where-the-app-cannot-know-steeringautomatic)).

```dart
final notices = ShellNotices();
final shortcuts = ShortcutTable([
  ShortcutSpec(
    id: 'next',
    what: 'Next channel',
    keys: 'Mod+J',
    also: {LogicalKeyboardKey.channelUp, LogicalKeyboardKey.pageUp},
    repeats: false,
  ),
]);

// In build, with the app's picture and any controls.
return ShellReachScope(
  reach: const ShellReach.television(),
  child: Focus(
    autofocus: true,
    onKeyEvent: shortcuts.handler({
      'next': () {
        final channel = changeChannel(); // The app returns the new name, or null at the end.
        if (channel == null) return false;
        notices.show(channel, replace: true);
        return true;
      },
    }),
    // A Material above the words, or they are drawn underlined.
    child: Material(
      color: Colors.black,
      child: Stack(
        fit: StackFit.expand,
        children: [
          picture,
          SafeArea(
            child: Align(
              alignment: AlignmentDirectional.bottomCenter,
              child: NoticeView.plain(
                notices: notices,
                style: const TextStyle(color: Colors.white, fontSize: 32),
              ),
            ),
          ),
        ],
      ),
    ),
  ),
);
```

The channel notice leaves on its own. Arrows and Tab pass by it, and presses go to the picture underneath. See [SHORTCUTS.md](SHORTCUTS.md) for the field rules, and [PIECES.md](PIECES.md), "Notices", for what the plain view does with a notice that has an action or stays.

## A shell

- The parts of a `ShellFrame` are left at their edges. The first arrow, while nothing has the focus, comes to the section: to the row that is chosen (`ItemTable.current`, `ItemTree.selected`), else
  to the first thing in it. The arrow to a line's end goes from the rail into the section or the open panel beside it, whichever had the focus last, and in a `ListDetail` from the list to the detail
  beside it; the one to its start goes back to the row, then to what of the rail is beside it. Up from a section comes to what is over it. A held arrow stays within its part, and where nothing lies
  that way the focus stays.
- caney puts the focus on nothing as a page opens, so OK does nothing there until an arrow has been pressed. Put a [`FirstFocus`](#the-first-focus-firstfocus) around what a person begins in, or
  give the control wanted first `autofocus`: a button or a row, since a text field of no `FirstFocus` opens the keyboard so.
- A divider takes no focus, so a size stays as it is there.
- Down from an `AppBar` with nothing in line below it, as from a Back over a column in the middle of a wide page, comes to the top of what is under the bar: of the topmost row, what is least to the side.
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

## What is out of sight

No arrow leaves the focus on what cannot be seen, in any scroll view, a dialog's body or a row that scrolls sideways.

- What a scroll view has clipped away is not level with a focus outside that view: a row below what is seen of a dialog's body is not beside the buttons under it. From outside, an arrow goes to what is
  seen of a view.
- Where nothing that is seen lies that way, it comes to what is scrolled away, the one the least way from being seen, and scrolls to it.
- Within the view the focus is in, the arrows go on past its edge, to what is next in it.
- What a move comes to is brought into view, whole where it fits, a `SettingsRow` with all its words. What is larger than the view is shown from its top or its left.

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

## A test

```dart
// package:caney/testing.dart, not in caney.dart
Future<ArrowWalk> walkWithArrows(Future<void> Function(LogicalKeyboardKey key) press, {int within = 8, int limit = 5000});
final class ArrowWalk { final List<String> reached, missed, traps, lost; }
```

It walks a screen as a remote does, from where the first arrow comes to, and never presses OK. `reached` is what an arrow comes to, `missed` what takes the focus and no arrow comes to, `traps` what
the arrows do not get away from, and `lost` the arrows that left the focus on nothing, each as the place and the key.

```dart
final walk = await walkWithArrows((key) async {
  await tester.sendKeyEvent(key);
  await tester.pumpAndSettle();
});
expect(walk.missed, isEmpty);
expect(walk.traps, isEmpty);
expect(walk.lost, isEmpty);
```

- The screen stands below a `ShellReachScope` with `Steering.arrows`.
- An arrow is pressed again up to `within` times where the focus stays, as along the rows of a table: a long table wants more. After `limit` presses in all it throws a `StateError`.

## On Android

The system draws a frame of its own around the whole Flutter view at the first key. `<item name="android:defaultFocusHighlightEnabled">false</item>` in `NormalTheme` (`values/styles.xml` and
`values-night/styles.xml`) takes it away; `caney create` writes it.

## Known limits

- In an `Autocomplete` with its options open and in a `DropdownMenu` on a desktop system, up and down are the options', and it is Enter that chooses, not `select`. On Android a `DropdownMenu` with
  `requestFocusOnTap: true` keeps up and down too, open or closed, so a remote does not leave it by them.
- An `AppLink` opens by Enter, and not by a remote's `select` or a pad's A.
- A field the app gave the focus to is typed into, so left and right stay in it until its keyboard is closed.
- With two `ShellFrame`s side by side, Right never goes from the first to the second.
- A late `autofocus` on a page takes the focus out of a Flutter dialog or a menu over it, where the page had it on nothing. A `showShellDialog` takes it back ([PIECES.md](PIECES.md)), but not while a menu is over it.
- A plain `autofocus` built in a `FocusScope` with no focused child (such as a `ShellFrame` section or a `ListDetail` pane) takes the focus from a control beside it, inside a `FirstFocus` too: use `FirstFocus.here` instead.
- Only a scroll view is taken to hide what is in it: what another widget clips or covers counts as seen, and a scroll view with `clipBehavior: Clip.none` as one that clips.
