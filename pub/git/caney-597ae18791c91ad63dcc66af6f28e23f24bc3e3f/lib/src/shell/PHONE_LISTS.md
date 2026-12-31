# A list page on a phone

What makes a page of rows fit a narrow window: brief rows here, the other pieces below. All of them are in `package:caney/shell.dart` (also in
`caney.dart`). The table itself is in [PIECES.md](PIECES.md), "A table of rows"; the filters over it in [FILTERS.md](FILTERS.md).

## Brief rows

```dart
final class ItemBrief {
  const ItemBrief({required String name, int nameLines = 1, Widget? sign, String? wrong, ItemTone tone = ItemTone.warning,
      List<String?> rest = const [], String? end});
}
enum ItemTone { warning, danger, muted }   // what `wrong` is
// Of ItemTable<T>:
//   ItemBrief Function(T row)? brief,
//   Widget? Function(BuildContext context, T row)? footer,     // with brief
//   EdgeInsetsGeometry? briefPadding,                          // with brief
```

```dart
ItemTable<Host>(
  rows: hosts, rowId: (host) => host.name, columns: columns,   // wide: these columns, as without
  brief: (host) => ItemBrief(
    name: host.name,
    wrong: host.full ? 'Disk almost full' : null,
    rest: [host.system, '${host.memory} GB'],
  ),
  footer: (context, host) => TextButton(onPressed: () => restart(host), child: const Text('Restart')),
)
```

- With `brief`, a row of a table narrower than `cardsBelow` says the name (on `nameLines` lines at most, for rows named by a sentence), what is wrong or wanted,
  and `rest` on one line with dots between, and has an arrow. Without `brief`, the whole cards are as before.
- `wrong` is in `LookTokens.warning`; in `danger` with `ItemTone.danger`; in `muted` with `ItemTone.muted`, for what a person chose (stopped on purpose): said, and asking
  for nothing.
- **What unfolds** in place: `card` if given, else the labelled cells of the columns after the first (the first is the name), then `footer` with the cells of the
  `actions` columns at the end of its line. A table of one column with none of these has no arrow. `below` is a row's still, under the card.
- **The line of buttons** reaches as far as the arrow above. A `TextButton` there is 8 wide at each side, so that its words begin where the labels do and end where
  the values do, and an icon button at the end is under the arrow. A `footer` with other text in it moves only for a button level with its middle, so that the text stays
  in line. A dialog opened from the context of a widget in that line has those narrower text buttons too.
- The table holds which rows are unfolded, by `rowId`, through a change of order and of width.
- **A press** opens the row (`onOpen`); with none it selects where rows can be selected, else it unfolds. The arrow unfolds always. What unfolded is not pressed.
- **Keys.** The arrow to the row's end unfolds the keyboard's row and the one to its start folds it, as in a tree; Enter does it where the row neither opens nor selects.
  The arrow button is one of the row's controls for Tab. With `Steering.arrows` the arrow to the end unfolds first and goes to the controls after.
- A screen reader hears the row by `rowName`, else by the brief's name, and the arrow as a button that is expanded or not (`ShellWords.briefArrow`).
- A finger presses the arrow in 48 by 48, drawn at 40, with nothing moved. Not beside a brief card's `menu`, nor where `briefPadding` leaves under 4 at the end.
- `briefPadding`, else `ShellLook.briefPadding`, is around what the row holds: 12 at the start, 6 above and below. Its start is also the sides of what unfolds.

## A brief card

```dart
class BriefCard extends StatefulWidget {
  const BriefCard({required String id, required ItemBrief brief, required Widget child, Widget? footer, Widget? menu, FocusNode? focusNode,
      VoidCallback? onOpen, Widget? wide, bool startsOpen = false, double briefBelow = 600});
}
```

```dart
ListView(children: [
  for (final job in jobs)
    BriefCard(
      id: job.id,
      startsOpen: job.id == asked,   // by a link
      brief: ItemBrief(name: job.name, wrong: job.fault, tone: ItemTone.danger),
      onOpen: () => open(job),
      menu: ToolMenu(icon: Icons.more_vert, tooltip: 'Actions for ${job.name}', items: () => actionsOf(job)),
      wide: JobCard(job),
      child: JobDetails(job),
    ),
])
```

A table's brief row, for a list of cards of the app's own: the same lines and arrow, and the same press, keys, remote and screen reader as above.

- Narrower than `briefBelow`, by its own room, it is brief and `child` unfolds under it, then `footer`, a line of buttons as under a table's row.
- With room it is `wide`, the app's whole card. With no `wide` it is `child` and `footer` in a card of the look, so `child` then has to name what it is.
- `focusNode` is the brief card's focus, for an app that gives it back after a page of its own closed; the app disposes it. It is in no tree while
  the card is whole.
- `menu` is a `ToolMenu` or another small control at the card's end, after the arrow. A press on it is its own, not the card's. It is a stop of its own
  for Tab and a screen reader; where arrows steer, the arrow to the line's end unfolds first and then comes to it, and the other one goes back. With no `wide`
  it is at the top end of the whole card too; a `wide` of the app's has its own. A table's brief row has no such place: its menu is `ItemTable.menu`. For the
  right button, a held finger and the menu key on a card, put it in a `MenuArea`.
- A press calls `onOpen`, else unfolds. Enter, OK and Space press it; the arrows to the line's end and start unfold and fold, and a remote's arrow down goes on into what
  unfolded.
- Whether it is unfolded is kept in the page's `PageStorage` by `id`, so it outlasts a rebuild and a lazy list that drops it. `id` is its own among the cards of a page.
- `startsOpen` unfolds it when first shown and again when it turns true; folded by the person it stays folded meanwhile. To scroll to it is the app's.

## One row of tools

`TableFilterBar` is the row. Folded, as it is on a phone and wherever its filters do not fit, it is the count of rows, then search, filters, sort and the page's own
`tools`, with the chips of what holds under it. Give it the table's `columns`, `sort` and `onSort`, since cards have no header:

```dart
TableFilterBar<Host>(
  filters: filters, onChanged: changeFilters,
  facets: result.facets, shown: result.rows.length, total: result.total,
  columns: columns, sort: sort, onSort: sortBy,
  tools: [ToolButton(icon: Icons.refresh, tooltip: 'Refresh', onPressed: reload)],
)
```

Don't draw a second line of buttons over it. Every rule: [FILTERS.md](FILTERS.md), "The bar and the empty table".

## The page's one action

```dart
class PageAction extends StatefulWidget {
  const PageAction({required String label, required IconData icon, required VoidCallback? onPressed, required Widget child,
      double floatBelow = 600});
  static double roomUnderOf(BuildContext context);
}
```

```dart
PageAction(
  label: 'New host', icon: Icons.add, onPressed: newHost,
  child: Column(children: [TableFilterBar<Host>(...), Expanded(child: ItemTable<Host>(...))]),
)
```

- Say it once, around the whole page. It takes all the room it is given, so give it a bounded one.
- **Narrower than `floatBelow`** the action is a button over the bottom corner at the line's end. It goes up over a notice's card, and is away while
  the keyboard is up. An `ItemTable` that scrolls keeps room under its last row. A list of the app's own adds `PageAction.roomUnderOf(context)`
  at its bottom, and so does a page that scrolls around a table with `scrolls: false`.
- **Wider, and with `Steering.arrows`**, the first `TableFilterBar` below draws it at the end of its row: a button with its words, or an icon with
  its name where the bar is folded. With no such bar it floats at any width.
- A dialog, a sheet or a menu over the page is not the page's: nothing of it moves.

## A hint

```dart
class HintButton extends StatelessWidget {
  const HintButton({required String about, required String text});
}
```

A small "i" beside a page's or a card's name, `about`. A press or OK opens `text` in a dialog, a sheet on a phone, under that name. A screen reader
hears a button, "About " and the name (`ShellWords.hintAbout`): the sentence is read when it is asked for, not at each pass over the name. It takes the
room of a `ToolButton`, so a page's explanation takes no line of its own.

## A row of badges

```dart
class BadgeRow extends StatefulWidget {
  const BadgeRow({required List<Widget> children, double spacing = 4});
}
```

One line of the `children` that fit, then "+N" for the rest: the last ones go first, so give them in the order of what counts. A press or OK unfolds
them all in place, on as many lines as they take, and the button there folds them again. What is away is not painted, pressed, focused or read out. A
screen reader hears the button as "Show 6 more" (`ShellWords.showMore`, `showFewer`). By what fits at each width, so no number is given. It asks no more
than the button of a room too narrow for one badge.

## Switches in a line

Choices that are each on or off (what else to show, which kinds) are one line that scrolls, not a wrap of chips over two: `ChoiceStrip.several`,
[CHOICES.md](CHOICES.md). What narrows a table's rows goes in `TableFilterBar`'s facets instead.
