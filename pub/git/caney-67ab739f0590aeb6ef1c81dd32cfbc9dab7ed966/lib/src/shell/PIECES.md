# The shell's pieces

The look, the words, the sections, the layout and the frame are in `AGENTS.md` beside this file.

Every control of these pieces shows the focus while it is marked (`AGENTS.md`, `ring`), with a pointer too: a ring in `LookTokens.focus`, `ShellReach.ring` wide, or a fill ("A screen across the room" there). A button
whose theme already draws another side when focused keeps that one.

### Tabs, tool buttons and their menus

```dart
class TabMark { const TabMark({required String label, Color? color, IconData? icon, int urgency = 0}); }   // a dot, or an icon; value equality
class ShellTab {
  const ShellTab({required String id, required String label, IconData? icon, Widget? symbol, String? tooltip, int badge = 0, TabMark? mark, bool closable = true});
}
class TabStrip extends StatefulWidget {
  const TabStrip({required String label, required List<ShellTab> tabs, required String? selected, required ValueChanged<String> onSelect,
      ValueChanged<String>? onClose, void Function(String id, int index)? onMove, void Function(String id, String label)? onRename,
      FutureOr<List<ShellMenuItem>> Function(String id)? menu, VoidCallback? onAdd, ShellMenuItems? addItems, String? addTooltip,   // onAdd or addItems
      Widget? leading, List<Widget> trailing = const []});
  static double heightOf(BuildContext context);
}
class ToolButton extends StatelessWidget {   // onPressed null: off
  const ToolButton({required IconData icon, required String tooltip, required VoidCallback? onPressed, String? keys, bool? selected, FocusNode? focusNode, bool autofocus = false});
  static double sizeOf(BuildContext context);
  static double iconSizeOf(BuildContext context);   // ShellLook.toolIconSize
}
typedef ShellMenuItems = FutureOr<List<ShellMenuItem>> Function();
class ToolMenu extends StatelessWidget { const ToolMenu({required IconData icon, required String tooltip, required ShellMenuItems items, String? keys}); }
class MenuArea extends StatelessWidget { const MenuArea({required ShellMenuItems items, required Widget child}); }   // a menu without a button
class ShellMenuItem {
  const ShellMenuItem({required String label, required VoidCallback? onPressed, IconData? icon, bool? checked, String? keys, Widget? trailing, String? semanticsLabel});
  const ShellMenuItem.divider();
}
```

- **Sizes** go by `LookTokens.density`: a strip and a panel's bar are 35 high and a button 28 for a pointer (`VisualDensity.compact`), 44 and 40 for a finger
  (`standard`), and in between for one between. Without a `density` it is Flutter's for the platform. A strip grows with the person's text size.
- **The strip never scrolls.** All labels whole (200 at most) where they fit; then labels of 76 at most; then icons alone; then labels of 44; then the rest is in a menu at the
  end, "+2", with the most urgent mark and the sum of the counts of what is in it. The selected tab always has its place and its whole label while there is room. A tab whose icon
  another tab has too is never its icon alone, nor one with a `symbol`.
- **It stays still.** Titles, counts and marks that change never move the selected tab: what is before it keeps its width. Under the pointer nothing grows: tabs closed one after the
  other keep their widths until the pointer leaves the strip.
- The strip holds no list. `onClose` (the button of the selected tab and of the one under the pointer, the middle button, Delete, the menu), `onMove` and `onRename` ask, and it draws
  what the app gives next. `onMove`'s index is the tab's place in the list with it taken out. A tab is moved by a drag, by Ctrl+Shift (Cmd on a Mac) with Left and Right, and by its
  menu; the new place is said to a screen reader. F2 or the menu renames in place; Escape or an empty name changes nothing.
- **Keys.** One Tab stop. Left, Right, Home and End move along the tabs drawn, Enter and Space select, Shift+F10 and the menu key open the tab's menu.
- A screen reader hears a tab list and tabs: the label, the count, the mark's label and "tab 2 of 5", in the menu too.
- **Menus.** Entries are asked for at each press, and may come later: "Loading", then the entries, "Nothing here" or that they could not be loaded (the error goes to
  `FlutterError.reportError`). An answer to a press that is over is dropped. An entry runs in the click itself, so it may open a window, a tab or a file chooser; Flutter's own `MenuItemButton`
  runs a frame later. The keyboard goes back to where it was as the menu opened, unless the entry moves it.
  While a menu of caney is open the system's Back closes it, the one opened last first, and does nothing else: no `PopScope` is told of it. The app's own `Navigator.maybePop()`
  closes an open menu of that route first too, and tells the route's `PopScope`s of a refused pop; `pop()` always leaves. A menu above the app's `Navigator`, on no route, does not
  have the app take Back: Android gives it one only where there is a page to return from. An app not started by `WindowsHost.run` has less of this: its own `PopScope` that refuses
  a pop on the same page is told of the Back that closes a menu; a menu inside a `Navigator` of the app's that passes no Back on, or above the app's `Navigator`, does not take it;
  and of two menus on two routes the older may close first.
- **A menu without a button.** `MenuArea(items: ..., child: row)` opens it by the right button at the pointer, by a held finger there, and by the menu key and Shift+F10 under the control in the child
  that has the focus; a screen reader has an action for it, `ShellWords.openMenu`. The list of a row's `ToolMenu` serves both. Put it around a `SideRow`, a tile or a card; a row of an
  `ItemTable` has `ItemTable.menu` instead. The child needs something that takes the focus, or the keys reach no menu. Presses, scrolling and drags of the child stay its own, and what in it
  answers the right button or a held finger itself keeps it: a `MenuArea` further in, a link, a tooltip, a `LongPressDraggable`, text that can be selected (in a browser with the browser's
  menu). The browser's own menu stays away elsewhere in the area. The action is on the child's own node for a screen reader, as with a `SideRow`; a child that is a node by itself, such as a
  `TextButton`, leaves it on one more stop around it, which has no name: put a `Semantics(container: true, label: ...)` with the name inside the area, or use a `SideRow`.
- The strip draws no line under itself: a panel's bar has one, and elsewhere it is the host's.
- In a panel: `ShellPanel(header: (context, controls) => TabStrip(..., trailing: [controls]))`.

### Links

```dart
class AppLink extends StatefulWidget {   // package:caney/links.dart
  const AppLink({required VoidCallback onOpen, Uri? address, VoidCallback? onOpenAside, ShellMenuItems? menu, String? label, BorderRadius? borderRadius,
      FocusNode? focusNode, required Widget child});
}
Uri? pageLink(String route);   // package:caney/web.dart: the whole address of a route of this app; null off the web, and where the app turned addresses off
```

- A press or Enter calls `onOpen`; the middle button, or either with Ctrl (Cmd on a Mac), opens it aside: `onOpenAside` (a window of the app, for one), else a new tab at `address`. The right button, a
  held finger and the menu key open a menu with both, the address to copy, and the app's own `menu`. With neither `address` nor `onOpenAside` every press opens it here.
- Buttons inside keep their presses. A screen reader hears one link, by its words or `label`. The copy is told in the window's `ShellNotices`, where there is one; one that failed says the address.
- `address` is not put on the page as an `href`, which a screen reader's click would follow beside `onOpen`: the browser shows no address on hover.
- On the web the browser's own menu stays away from a tab's and a link's; elsewhere on the page it is as the app has it.
- What was measured, and where: `tool/browser_test/MEASURED.md`, "Links".

### Splits and the side pane

```dart
class ResizeDivider extends StatefulWidget {
  const ResizeDivider({Axis axis = Axis.horizontal, String? label, String? value, String? increasedValue, decreasedValue, bool growsTowardEnd = true,
      double step = 16, required ValueChanged<double> onDelta, required VoidCallback onEnd, required VoidCallback onReset});
}
enum SplitPart { first, second }
class SplitPane extends StatefulWidget {
  const SplitPane({required Widget first, second, Axis axis = Axis.horizontal, SplitPart sized = SplitPart.first, required double size,
      double? defaultSize, double minSize = 120, double maxSize = double.infinity, double otherMin = 120,
      ValueChanged<double>? onChanged, ValueChanged<double>? onEnd, VoidCallback? onReset, String? label, double step = 16, Key? dividerKey});
}
class SidePane extends StatelessWidget { const SidePane({required String title, required Widget body, Widget? trailing, List<Widget> aboveDivider = const [], Widget? footer, EdgeInsetsGeometry? titlePadding}); }
class SideRow extends StatelessWidget { const SideRow({Widget? leading, String? title, Widget? titleWidget, String? subtitle, bool selected = false, required VoidCallback onTap, List<Widget> trailing = const []}); }
```

- `axis` is the axis the panes lie along: `Axis.horizontal` is a vertical bar between panes side by side. It draws a 1 px line
  (3 px, accent, while hovered, focused or dragged) and at its middle a mark of 4 by 32 px in the scheme's `outline` that says it moves. In a `SplitPane`, the
  frame's included, the line is all it takes of the room; a mouse takes hold of it over 5 px, and a finger or a pen over 24, laid over both panes: a drag along the axis alone; taps and
  scrolls the other way are the pane's. The bar stays at a pointer that went past a limit and comes back. A `ResizeDivider` an app places by itself is 9 px wide. `ResizeDivider` reports the distance asked, positive toward the end of the axis (left in right-to-left
  text), and leaves limits to its owner: a drag reports each move and then `onEnd` once; an arrow key moves `step` (Shift: four times that) and calls `onEnd`; Home and a
  double click call `onReset`. Up and Down are for `Axis.vertical`, Left and Right for `Axis.horizontal` (reversed in right-to-left text). It takes the focus on a
  press, a drag start and a double click. It is a slider to a screen reader, with `label` (`ShellWords.resize`), `value`, `ShellWords.resizeHint`, and increase and decrease actions,
  which make the size larger and smaller whichever side of the bar the sized pane is on (`growsTowardEnd`).
- `SplitPane` has one pane, `sized`, whose `size` the person changes; the other takes the rest. `size` is the start and what the app gives afterwards (a new
  value replaces the held one). The size stays within `minSize`, `maxSize` and what `otherMin` leaves; when the room is smaller than both minimums the
  sized pane gives way first, then the other, so nothing overflows. `onChanged` is told every step, `onEnd` at the end of a drag, a key press or a reset, with the
  size held. Home and a double click return to `defaultSize` (the first `size` when null), told to `onReset` where it is given in place of the other two: the
  frame's dividers forget the size in the layout then. Its divider's value is `ShellWords.pixels(size)`. A `SplitPane` may
  hold others and needs a bounded extent along `axis`.
- `SidePane` is a title (a semantics header, two lines at most), a `trailing` control, `aboveDivider` widgets, a divider, `body` filling the rest, and a `footer`, on
  `ShellLook.rail`. `SideRow` is a button with `selected` on `ShellLook.selected`, an icon or picture, a title and a second line, each one line with ellipsis.
  By `LookTokens.density`: for a pointer the pane's title is in `titleSmall` on a line as high as a panel's bar and a row's in `bodyMedium`; for a finger they are `titleLarge` and `bodyLarge`.

### A list and its detail

```dart
class ListDetail extends StatefulWidget {
  const ListDetail({required Widget list, required Widget? detail, required VoidCallback onClose, Widget? empty,
      SplitPart sized = SplitPart.second, double size = 480, listMin = 360, detailMin = 360, maxSize = double.infinity,
      ShellLayout? layout, String? id, ValueChanged<double>? onResized, String? label, detailLabel});
  static bool isBeside(BuildContext context);   // false in a detail that is a page: draw a button that goes back
}
```

- Beside each other where its own room has `listMin` and `detailMin`, else one at a time, the detail over the list as a page. With nothing chosen (`detail` null) `empty` is beside the list, or the
  list has all the room. The app holds what is chosen; `onClose` asks it to give null. Nothing is added to a browser's history.
- The list keeps its `State` and its scroll under a page. The detail keeps its `State` between the two forms by its key: give each choice a key, or two share one `State`. Into a window or full
  screen it goes along only if the app moves it there; while it is out give `detail: null`.
- `sized` is the pane with the size (`first` the list, `second` the detail), the other takes the rest. `onResized` tells the size once, at the end of a drag; the panes themselves are laid out at
  each step. With `layout` and `id` it is remembered (`ShellLayout.paneSize`), else kept while the widget is.
- As a page: back and Escape call `onClose`, Escape only when nothing in the detail took it (a terminal keeps it). The focus goes to the detail and returns to where it was in the list; beside
  each other it stays where it is. A screen reader hears `detailLabel` and not the list. In a section that is hidden, back is not its.

### Dialogs

```dart
Future<T?> showShellDialog<T>(BuildContext context, {required WidgetBuilder builder, double maxWidth = 560, double sheetBelow = 600,
    bool Function(ShellDismissal cause)? dismissible, String? label, bool selectableText = true});   // selectableText: TEXT.md
enum ShellDismissal { outside, escape, back, drag }
class ShellDialog extends StatelessWidget {
  const ShellDialog({required String title, required Widget body, Widget? leading, List<Widget> actions = const [], bool scrolls = true});
}
```

- In the middle of the window; a sheet along the bottom of one narrower than `sheetBelow`. It changes between the two with the window, and its content keeps its `State`. It keeps clear of the screen's edges, and its content finds none in its `MediaQuery`. The keyboard
  of a phone pushes it up. Close it with `Navigator.of(context).pop(answer)` from inside, which `dismissible` is not asked about.
- `dismissible` is asked with what caused the dismissal: a press on the ground, Escape (only when nothing in the dialog took it), back, or the sheet pulled down (its handle pressed too). False
  leaves it open: to ask "Discard?" first, show another dialog from there, answer false, and pop this one when the answer comes. With none, Escape and a press on the ground close the dialog whatever a `PopScope` in it says:
  a form with something to lose gives `dismissible`.
- It opens in the window of `context`: a panel out in a window has a `Navigator` of its own there, so `showDialog` and menus open there too.
- `ShellDialog` has its title in `titleMedium` for a pointer and `titleLarge` for a finger, keeps it and its actions in view and scrolls the body, with a line at the edge where the body goes on; `scrolls: false` for a body that scrolls itself. The main action is the last of `actions`; where they do not fit beside
  each other they are on lines of their own, the main one first. In a very low window the title and the actions scroll each in its own part, so nothing overflows.
- To follow something that changes while it is open, put a `ListenableBuilder` around the `ShellDialog` in `builder`; a field in the body keeps its text.
- It keeps the focus: what takes it on a page below (a late `autofocus`, a `requestFocus`) gives it back, and has it once the dialog closes. A field of the dialog hears a loss and a gain then. Not under a menu over it.
- With a remote a control in it has the focus as it opens, a field with no keyboard, its `autofocus` too: it has a `FirstFocus` of its own ([ARROWS.md](ARROWS.md), "The first focus"). Give the button that keeps what is there `autofocus`.
- A screen reader hears it as a dialog named by its title (`label` for content of the app's own); in a browser the title is an `<h2>` in it as well; the ground and the handle are `ShellWords.closeDialog`.
- **A form with text to select above it** needs nothing; a `SelectableText` or a `SelectionArea` of the app's own takes the focus from it ([TEXT.md](TEXT.md), "The keys").

### A page that Escape leaves

```dart
class EscapeLeaves extends StatefulWidget { const EscapeLeaves({required Widget child}); }
MaterialPageRoute<void>(builder: (context) => Scaffold(body: EscapeLeaves(child: const Editor())));
```

A route of the app's own, no dialog, has nothing for Escape. Wrapped, Escape pops it as Back does (`Navigator.maybePop`):

- First of all the page has to be shown (no `KeptAlive`, `IndexedStack`, `Visibility` or `Offstage` above hides it) and the focus on its route, in it or beside it, or on nothing: not in
  another pane's `Navigator`, nor on a dialog or a page that a `Navigator` within it has over that.
- What is in `child` and has a use for the key has it first: the app's own bindings (`CallbackShortcuts`, a `Focus(onKeyEvent:)`, a `Shortcuts` with an action), a field being composed in,
  an open `MenuAnchor` or `DropdownMenu`, an open drawer, the offered words of an `Autocomplete`, the menu of a field's or a `SelectionArea`'s selection, a menu or a panel of caney's, an open
  tooltip. A shut menu and a field with none of these have no use, though Flutter keeps the key in them; a field with an `onKeyEvent` of its own inside a shut `MenuAnchor` does keep it, and
  the page is not left from there.
- A `PopScope` is heard: a guarded form is asked, and what it opens then (a "Discard?") is not closed by the same press.
- Of a page inside another (a nested `Navigator`) the inner is left, and the outer once that has nothing to pop. A page on a nested `Navigator` is not left while a control outside that
  `Navigator` has the focus.
- One press leaves one page: its repeats and its release reach nobody. With Shift, Control, Alt or Meta held it is not this key.
- Where there is nothing to pop (the first route) nothing is taken. In a browser's full screen Escape is the browser's.
- Put it around the page's content, not around the `Navigator`; a drawer or a bar of the `Scaffold` outside it is still on its route.

### A choice out of a few, and a command to copy

```dart
class SegmentOption<T> { const SegmentOption({required T value, required String label, IconData? icon, String? tooltip, bool enabled = true}); }
class SegmentedChoice<T> extends StatelessWidget {
  const SegmentedChoice({required String label, required List<SegmentOption<T>> options, required T? selected,
      required ValueChanged<T>? onChanged, bool compact = false});   // label: what is chosen, for a screen reader; onChanged null: off
}
class CommandLine extends StatefulWidget { const CommandLine(String command, {TextStyle? style}); }   // style over bodyMedium in 'monospace'
```

- `SegmentedChoice` has its options beside each other where all their labels fit whole in the width its parent allows, at the person's text size; else it is a button with the chosen
  label and a menu of the same options. Where the width has no limit (in a `Row`, not `Expanded`) it is always segments. It has no intrinsic size: in an `IntrinsicWidth` give it a width.
- `onChanged` is not told the value already chosen. A `selected` that no option has, or null, leaves none chosen, and the menu's button then says `label`. An option that is not `enabled`
  keeps its place; its `tooltip` can say why. `compact` is lower, for a row of tools: 28 for a pointer, 32 for a finger. The chosen one is on `ShellLook.selected`, in bold.
  While keys are in use the option with the focus is filled with the look's `focus` colour. Tab or an arrow that comes into the choice from outside lands on the chosen option.
- `CommandLine` is in `package:caney/command_line.dart` (also in `caney.dart`), not in `shell.dart`: it needs `copyText`, and the shell alone brings no file or link plug-in. It shows the command whole, left to right in every language: it wraps between its words, so a flag is in two only when it is longer than a line, and one with line breaks of its own keeps them. It can be selected, is one text to a screen reader, and has a button that copies it by `copyText`: a check mark and "Copied" for 2 seconds, or
  under the line `ShellWords.copyRefused`, which stays until a press that copies. It needs no `ShellNotices`. The `monospace` family is the platform's; in a browser give a font of the app's own
  in `style`.

### A table of rows

```dart
typedef ItemSort = ({String column, bool ascending});
class ItemColumn<T> {
  const ItemColumn({required String id, required String label, required Widget? Function(BuildContext context, T row) cell,
      double? width, int flex = 1, double minWidth = 80, bool sortable = false, bool atEnd = false, bool actions = false, int? leaves});
}
class ItemTable<T> extends StatefulWidget {
  const ItemTable({required List<T> rows, required String Function(T row) rowId, required List<ItemColumn<T>> columns, String Function(T row)? rowName,
      ItemSort? sort, ValueChanged<String>? onSort, ValueChanged<T>? onOpen, onOpenAside, FutureOr<List<ShellMenuItem>> Function(T row)? menu, String? current, Set<String>? selected, ValueChanged<Set<String>>? onSelected,
      Widget? Function(BuildContext context, T row)? below, Widget Function(BuildContext context, T row)? card, Widget? empty,
      double cardsBelow = 600, double? minRowHeight, EdgeInsets padding = symmetric(horizontal: 12), bool scrolls = true});
}
```

- The app sorts, narrows and holds what is selected; the table draws `rows` as given. It keeps no row it built: each build asks the cells in view again, so a cell may
  read something beside its row. As the keyboard's place or the focus moves, only the row left and the row reached are built. `rowId` is unique (an assertion) and stays with its row.
- **Columns.** One with `width` has it; the others share the rest by `flex`, none below `minWidth`. Where they do not all fit, those with `leaves` go, the lowest number first; then all
  give way alike. A row is at least `minRowHeight` high: null is 32 for a pointer and 44 for a finger. A selected row and the lines go to the table's edges; `padding`'s sides are inside them. A cell may be null, may wrap (its row grows) and may hold controls. A header is two lines at most. `onSort` is told the id of a `sortable` column pressed;
  which way it sorts then is the app's, and `sort` draws the arrow.
- **Cards.** Below `cardsBelow` of the table's own width a row is a card: the first column's cell, then each other's label and cell, a null cell with no label, and the cells of `actions` columns
  at the end of its first line, or, where the first cell needs that room, on a line of their own under the rest. `card` draws the content in place of the labelled cells; the actions are beside it where
  it takes no more width than it needs, and under it where it takes all. 0 keeps columns at every width, better for numbers that are read down. Cards have no header, so the sort needs
  a control of the app's there.
- **Keys.** The rows are one Tab stop, and Tab goes from there to the controls in the cells of the row the keyboard is at, then out of the table; a row's checkbox is no stop,
  since Space does the same. Tab into rows that were scrolled is at the first in view, or brings the keyboard's row back. Up, Down (K, J), Page Up, Page Down, Home and End move a place that is a row's id: it goes with its row when the order changes or a row comes, passes to
  the row in its place when it is gone, and its row is scrolled into view, however far. Enter opens, Space selects, and Ctrl+A (Cmd+A) selects every row shown where rows can be selected. A key pressed in a control of a cell is that control's.
- **Many rows.** A scroll bar pulled, a jump and the keys build the rows they land on and none between, of 100,000 too, though rows are of any heights: a row never laid out is taken to be as high as
  the first ones were on average, so the bar's length and place are a close guess, and a row in view does not move when a guess above it is measured. Rows that come or go above those in view leave
  them where they are; at the very top a new first row is seen. After another order (most rows in view no longer follow each other) the place in the table stays, not the row. Each build of the table asks `rowId` of every row.
- **Presses.** `onOpen`, or with none a press selects. `onOpenAside` is told of the middle button and of a press with Ctrl or Cmd, inside the click, so `openLink` may open a tab there; it is not a link,
  and has no link's menu. With none of `onOpen`, `selected` and `menu` the rows take no focus.
- **A row's menu.** `menu` gives the entries of a row's menu, as for `MenuArea`: the right button and a held finger on the row, the menu key and Shift+F10 for the row the keyboard is at, which is brought into view
  first, or under the control in it that has the focus. The keyboard goes to the row the menu was of. With `menu` alone the rows take the focus too. What is `below` a row is outside of it.
- **The row shown beside the table.** `current` is the id of the one whose detail is open: it has the ground of a selected entry and a bar at its start, and a screen reader hears it as selected. With checkboxes too, selected
  is said of the checkbox alone.
- **Selecting.** `selected` with `onSelected` puts a checkbox before each row and one for all shown, in three states. That one adds or takes away the rows given; ids that are not among them stay.
- `below` is unfolded under its row, outside of what is pressed. `scrolls: false` builds all rows in the height they need, for a short table in a page that scrolls; otherwise the table
  needs a bounded height and builds what is in view.
- A screen reader hears each cell after its column's label, the row by `rowName` with whether it is selected, and the page's focus is on the row the keyboard is at. The table roles are
  not used: Flutter allows none with a scrolling list between a table and its rows.
- What was measured, and where: `tool/browser_test/MEASURED.md`, "A table of rows".

### Settings, and a place with nothing in it

```dart
class SettingsGroup extends StatelessWidget { const SettingsGroup({String? title, String? description, Widget? trailing, required List<Widget> children}); }
class SettingsRow extends StatelessWidget {
  const SettingsRow({required String title, String? description, Widget? content, leading, note, control, below, bool indented = false, bool enabled = true,
      bool controlEnabled = true, bool controlSaysTitle = false,
      Widget? value, VoidCallback? onTap, bool autofocus = false, List<Widget> after = const []});   // onTap: no control; autofocus: only with onTap
}
class SettingsSwitch extends StatelessWidget {   // onChanged null: off
  const SettingsSwitch({required String title, String? description, Widget? leading, note, required bool value, required ValueChanged<bool>? onChanged, bool indented = false});
}
class EmptyState extends StatelessWidget {
  const EmptyState({IconData? icon, Widget? symbol, required String title, String? body, Widget? content, List<Widget> actions = const [], bool problem = false});
}
class QrPicture extends StatefulWidget { const QrPicture(String data, {required String label, double size = 220, Widget? tooLong}); }   // package:caney/qr.dart
```

- A `SettingsRow` has its control at the end, and under its words where it is narrower than 380 (more with larger text); the control keeps its state between the two. It has at most 6 tenths of
  the row, so a `SegmentedChoice` there is a menu where it is too wide. `note` is beside the title ("Set by your organisation"), `content` in place of the description, `below` in the
  whole width. `enabled: false` makes all of it faint and dead, `controlEnabled: false` the control alone.
  A screen reader hears the title, `content` and `value` as one, and a button or a link there on its own.
- `value` is a short word or mark, drawn in `muted`, beside the words at every width, at most half the row.
- `onTap` makes the row one button, for a press anywhere on it, Enter, Space and a remote's OK, heard with all it says. No `control` with it (an assertion): buttons and links go in `after`. `autofocus`
  only with it (an assertion). It needs a `Material` above, as a `SettingsGroup` gives.
- `after`: buttons at the row's end, each pressed for itself and off with the row. The arrow to the row's end goes along them, the one to its start back to the row.
- With `Steering.arrows` a row is at least 56 high, its words in the middle. With `Steering.automatic` it is by the pointer too, so that nothing moves as a remote or a mouse takes over.
- A second line in a colour (a fault, a state) is `content`: a `Text` with its whole style, `bodySmall` in `LookTokens.danger`, say.
- A control that says the title itself (a `SegmentedChoice` with the title as its `label`) gets `controlSaysTitle: true`, or a screen reader hears it twice. `SettingsSwitch` is one switch to
  it, and a press anywhere on the row changes it.
- `EmptyState` is in the middle of its room, scrolls where that is low, and leaves its picture out below a height of 200. `problem: true` is for what failed: said as it appears, its icon in
  `LookTokens.danger`. It has no retry of its own: give a button.
  Where arrows steer and nobody has the focus, its first action gets it (a `FirstFocus`, [ARROWS.md](ARROWS.md), "The first focus").
  It measures its room, so it cannot say how high it would like to be: in slivers put it in a plain `SliverFillRemaining`, not in one with `hasScrollBody: false`, nor in an `IntrinsicHeight`.
- `QrPicture` is black on white in every theme, in whole pixels of the screen, with an edge of 4 modules (error correction M). A screen reader hears `label` and never the data, which may be a
  secret. Above 2,331 bytes `tooLong` is shown.

### A part loaded later

```dart
class DeferredPart extends ChangeNotifier { DeferredPart(Future<void> Function() load);
    bool get isReady; Object? get error; Future<void> load(); }
class DeferredView extends StatefulWidget { const DeferredView({required DeferredPart part, required WidgetBuilder builder}); }
```

```dart
import 'reports.dart' deferred as reports;
final reportsPart = DeferredPart(reports.loadLibrary);          // one for each part
DeferredView(part: reportsPart, builder: (context) => reports.Reports())
```

- Nothing is drawn for the first 250 ms, then a spinner a screen reader calls `ShellWords.partLoading`, then `builder`'s. A part
  that is here is drawn at once. It fills its room.
- **One load** for all; `load()` fetches ahead. A failure goes to `FlutterError` and every view. Try again or the next to ask
  starts anew, as after 20 s without an answer (buttons under the spinner); the first answer counts.
- **In a browser** a failure also offers to load the page again (`partUpdated`, `reloadPage`): a server
  updated under an open page no longer has the old part. What the person had not saved is lost, so it is theirs to press.

### Command palette

```dart
class CommandItem {
  const CommandItem({String? id, required String label, String? detail, IconData? icon, Widget? symbol, List<String> keywords = const [],
      String? group, required VoidCallback run});   // symbol: drawn in place of icon; keywords: matched, never shown
}
typedef CommandSource = FutureOr<List<CommandItem>> Function(String query);
class CommandPalette extends StatefulWidget {
  const CommandPalette({List<CommandItem>? items, CommandSource? source, Listenable? refresh, VoidCallback? onClose, int limit = 100});   // items or source
  static Key rowKey(int index);
}
Future<void> showCommandPalette(BuildContext context, {List<CommandItem>? items, CommandSource? source, Listenable? refresh, int limit = 100});
```

- For a pointer a command is one line, its `detail` beside its label; for a finger the detail is under it.
- The palette's field takes the focus. Every word typed must be in a label, detail or keyword (any case, accents or none); a label equal to the text comes first, then labels that begin with it, the rest in the
  given order. Up and Down choose (wrapping), the chosen row is brought into view and is `selected` to a screen reader; Enter (or the keyboard's done) runs it; Escape calls `onClose`. While an input method composes a word these keys are its own. A
  choice calls `onClose` first, then `run`. A `source` is asked for the empty query when the palette opens and for each query after; it may answer at once or later, and the palette shows
  "searching" (no rows, Enter does nothing) until it answers; an answer to a query that is no longer the latest is dropped, and one that fails shows `ShellWords.paletteFailed`. A line under the
  field is a live region with the count (`ShellWords.paletteFirst`, "First 20 of 143 results", when more match than `limit`, which cuts the best ones before
  they are grouped), "nothing matches", "searching" or the failure. `showCommandPalette` shows it in a dialog near the top, closed by Escape, a click outside or a choice.
- `group` is a heading over its rows (a semantics header): rows with none come first, then each group in the order its first row comes. Up and Down pass over
  headings, and a filter that empties a group leaves its heading out.
- When `refresh` tells, the items are filtered again, or the source asked again, for the text as typed. The row chosen when they come stays chosen while it is still there (by
  `id`, else by label and group), else the first is; the rows stay on screen while the source is asked again, with no "searching" between.
- The keys that open it, and the app's others: [SHORTCUTS.md](SHORTCUTS.md).

### A bar that hides

```dart
class EdgeBar extends StatefulWidget {
  const EdgeBar({required Widget bar, required bool hides, Duration after = const Duration(seconds: 2), required Widget child});
}
```

- For a film or another computer's screen that fills the window: `hides: false` has the bar above `child`, `hides: true` over it, gone `after` a pause. It comes back as the pointer touches the top edge, a finger is pulled
  down from there, or the keyboard goes into it, and stays while either is in it. `child` keeps its `State` and has every press and hover while the bar is away. It never hides under a screen reader.
- With `WindowFullscreen`: `ValueListenableBuilder(valueListenable: fullscreen, builder: (context, on, _) => EdgeBar(hides: on, ...))`.

### Notices

```dart
enum NoticeKind { info, success, warning, error }
class NoticeAction { const NoticeAction({required String label, required VoidCallback onPressed}); }
class ShellNotices extends ChangeNotifier {
  ShellNotices({Map<NoticeKind, Duration?> durations = defaultDurations, Duration actionDuration = const Duration(seconds: 10)});
  static const Map<NoticeKind, Duration?> defaultDurations;   // 5 s for info, success and warning; error: null, it stays
  static ShellNotices of(BuildContext context);   static ShellNotices? maybeOf(BuildContext context);   // the queue of the context's window
  Duration? durationOf(ShellNotice notice);
  static const Duration stays;                                // a duration: until it is dismissed
  void show(String text, {NoticeKind kind = NoticeKind.info, NoticeAction? action, Duration? duration, bool replace = false});
  void dismiss();
  ShellNotice? get current;  int get waiting;  bool held;   // set by NoticeView
}
class ShellNoticesScope extends InheritedWidget { const ShellNoticesScope({required ShellNotices notices, required Widget child}); }
class NoticeView extends StatefulWidget {
  const NoticeView({required ShellNotices notices});
  const NoticeView.plain({required ShellNotices notices, TextStyle? style});
}
```

- One queue, one notice at a time, in order. A notice stays as long as `durations` gives its kind, and at least `actionDuration` with an action; a kind given null,
  or left out, stays until it is dismissed (an error, by default). `show(duration:)` gives one notice its own time, `ShellNotices.stays` none. The next notice waits behind one that stays, and the card shows how many wait
  (`ShellWords.noticesWaiting`), so nothing is lost and nothing is drawn twice. While the pointer or the focus is on a notice (`held`) it does not time out, and the
  full time starts again when it is let go. The same notice (text, kind, action label) shown again right behind itself is not queued twice. An action runs and then dismisses its notice; the close
  button dismisses. `NoticeView` draws the current notice as a card at most 480 wide on `LookTokens.raised`, its icon in the kind's colour (`accent`, `success`, `warning`, `danger`); the text is a live
  region whose label is `ShellWords.noticeKind(kind)` and the text. The action is on the line of the text where the text is as well beside it, and under it otherwise; a screen reader
  and Tab find the text, how many wait, the action and the close button in this order in both. The frame places it; it draws nothing when there is no notice.
- `show(replace: true)` replaces the current notice immediately and leaves the waiting queue in order. It starts the new notice's full time even when the words match. A held card stays held,
  with the full time starting on release. A screen reader's live region updates when its announcement changes and stays the same for identical words and kind.
- A replaced notice that stays until dismissed, or has an action, is not lost: it comes back in front of the queue, with its full time, once what replaced it has gone, and once however many replaced it
  meanwhile. A notice that was itself shown with `replace` is gone when replaced, whatever it is, and `dismiss()` takes away what is shown. A pressed action takes its notice along, also when its
  `onPressed` replaced it.
- `NoticeView.plain` draws just the current notice's text in the supplied `style` over the inherited text style. Place it over a picture or wherever the app wants it. It takes no presses or focus,
  never holds the timer and still exposes a live region with the notice's kind and text. Use a separate queue when the frame already has its own view. See
  [the television example](ARROWS.md#channel-keys-and-a-notice-over-the-picture).
- **The plain view has no button**, to press or to close. A notice with an action draws nothing there, and holds the queue for its usual time. One that stays (an error, by default) is drawn until the app
  takes it away, and comes back after each `replace`. So show no actions in a queue drawn this way, and either give what would stay a time
  (`ShellNotices(durations: {...ShellNotices.defaultDurations, NoticeKind.error: const Duration(seconds: 8)})`) or call `dismiss()` when it is no longer true, while it is the `current` one.
- A window shows its own notices: `ShellNotices.of(context)` finds the queue of the `ShellNoticesScope` above, which the frame gives its window and each window a
  panel goes out to, each with its `NoticeView`, so a notice is shown and read out once, where the person is. Two `NoticeView`s over one queue at the end of a
  frame are an assertion. A panel's window keeps the frame's `durations` and `actionDuration`.
- While a page, a dialog or a menu of the app's navigator covers the frame, or a sheet, a full-screen panel or the drawer of its own is open, its notice is drawn in the root overlay above it, at the same place of the
  window, and can be pressed there.
