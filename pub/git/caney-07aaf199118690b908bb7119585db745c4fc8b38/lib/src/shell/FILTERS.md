# Filters over rows

`package:caney/shell.dart` also exports these through `caney.dart`.

## What is chosen

```dart
TableFilters({String query = '', Map<String, Set<String>> chosen = const {}})
const TableFilters.empty()
// TableFilters members
String get query;
Map<String, Set<String>> get chosen;
int get activeCount;
TableFilters withQuery(String text);
TableFilters withValues(String facet, Set<String> values);
String encode();
static TableFilters? tryParse(String text);
factory TableFilters.fromAddress(Uri address, {Iterable<String> facets = const []});   // facets: their IDs
static ItemSort? sortFrom(Uri address);
Uri inAddress(Uri address, {Iterable<String> facets = const [], ItemSort? sort});
TableFilterResult<T> apply<T>(Iterable<T> rows, {String Function(T row)? searchText,
    List<TableFacet> facets = const [], Iterable<String> Function(T row, String facet)? valuesOf});

const TableFacet(String id, {required String label, List<TableFacetValue> values = const [], bool multiple = false})
const TableFacetValue(String id, {String? label, int count = 0})
String foldForSearch(String text);
// TableFilterResult<T> members
List<T> get rows;
int get total;
List<TableFacet> get facets;
```

`TableFilters` is a value. `activeCount` counts one for non-blank search text and one for each chosen value.
Construction copies the choices and drops empty sets. `withValues` replaces a facet's choices. Pass an empty set to remove them.
`encode` makes JSON with the IDs in a stable order, to keep anywhere. `tryParse` returns null for unreadable text. For a page's address, below.

### In a page's address

`inAddress` writes the filters and the sort into an address's query: `q` for the search, each facet's ID once for each value, `sort=age` or `sort=-age`.
`fromAddress` and `sortFrom` read them. What else is in the query stays, so a facet may not be named `q` or `sort`. A query that is no text names nothing.

With a [`ScreenAddress`](ADDRESS.md), a link and a reload then open the list filtered. Another query of the same path takes the entry's place, so Back
leaves the page and undoes nothing typed. These lines write the search a moment after the last key, and a choice at once:

```dart
class Runs extends ChangeNotifier {
  static const facets = ['state', 'owner'];
  Uri at = Uri(path: '/runs');        // the list's address, as last written
  TableFilters filters = const TableFilters.empty();
  ItemSort? sort;
  Timer? _later;

  void open(Uri address) {            // ScreenAddress.show
    _later?.cancel();
    at = address;
    filters = TableFilters.fromAddress(address, facets: facets);
    sort = TableFilters.sortFrom(address);
    notifyListeners();
  }

  void narrow(TableFilters next) {    // TableFilterBar.onChanged
    final typing = next.query != filters.query && next.query.isNotEmpty;
    filters = next;
    notifyListeners();                // the rows at once, the address not yet
    _later?.cancel();
    _later = Timer(Duration(milliseconds: typing ? 400 : 0), _write);
  }

  void sortBy(String column) {        // onSort
    sort = (column: column, ascending: sort?.column != column || !sort!.ascending);
    _later?.cancel();
    _write();
  }

  void _write() {
    at = filters.inAddress(at, facets: facets, sort: sort);
    notifyListeners();
  }

  @override
  void dispose() {
    _later?.cancel();
    super.dispose();
  }
}

final runs = Runs();
final address = ScreenAddress(home: (context) => RunsPage(runs), changes: runs, shown: () => runs.at, show: runs.open);
```

In an app with more pages, `open` is called for the list's address alone and `shown` gives `at` while the list is on the screen. With a `PageStack`, `_write`
is `replace` of the list's page. `ShellRoutes` keeps one value for a name, so it does not hold a facet with several.

### Rows here

```dart
final result = filters.apply(
  rows,
  searchText: (row) => row.name,
  facets: const [TableFacet('kind', label: 'Kind', multiple: true)],
  valuesOf: (row, facet) => row.kinds,
);
final bar = TableFilterBar(
  filters: filters, onChanged: changeFilters,
  facets: result.facets, shown: result.rows.length, total: result.total,
);
// Put the bar over ItemTable(rows: result.rows, ...).
```

Keep `filters` in the app's state. `changeFilters` stores the new value and redraws.
For local search, every whitespace-separated word must occur in `searchText`, ignoring case and the marks of letters. A row can have zero or more values per facet.
Any chosen value within a facet matches. All chosen facets and the text must match. A missing facet or value cannot match.
`total` counts the input rows. The result keeps their order. Sort the input or the result as needed.
Each facet value counts rows matching the text and the choices in the other facets. A row counts once per value.
Values given in the facet keep their label and place. Values found in rows come after them, in discovery order, with their IDs as labels.
Counts in the input facets are replaced. For search alone, leave out `facets` and `valuesOf`. For facets alone, leave out `searchText` and use empty search text.

### The host filters

```dart
final bar = TableFilterBar(
  filters: filters, onChanged: changeFilters,
  facets: answer.facets, shown: answer.rows.length, total: answer.total,
);
// Put the bar over ItemTable(rows: answer.rows, ...).
```

The app keeps each new choice and asks its host. It supplies the `TableFacet` list with the host's labels and counts, the number of rows shown and
the total before these filters. The app handles loading and applies the latest answer. Supply stable, unique facet IDs and unique value IDs within each facet.
The bar does not apply filters to the host's rows. It sends each search edit and each facet choice as a new `TableFilters`.

### Accents

`foldForSearch` is `text` in lower case without the marks of its Latin letters: "camion" finds "Camión" and the other way round, and "pina" finds "piña". `apply`,
a facet's search and the command palette compare what it gives. It knows the marked letters of the European languages and takes away combining marks. Letters that are not a
plain one with a mark (`ß`, `æ`, `þ`) stay, and so do those of other alphabets. A host that filters says for itself what matches.

## The bar and the empty table

```dart
TableFilterBar<T>({required TableFilters filters, required ValueChanged<TableFilters> onChanged,
    required int shown, required int total, List<TableFacet> facets = const [], bool searchable = true,
    FocusNode? searchFocus, bool? folded, int filterLines = 1, TableSelection<T>? selection,
    List<ItemColumn<T>> columns = const [], ItemSort? sort, ValueChanged<String>? onSort, List<Widget> tools = const []})

Widget tableFilterEmpty({required TableFilters filters, required int total,
    required ValueChanged<TableFilters> onChanged, Widget? empty})
```

The bar wraps search, facets and removable choices. A facet's values, with their counts, open in a menu under its chip. It stays open over several choices with
`multiple: true` and closes after one without. Escape and Back close it and give the focus back to the chip. In the folded bar, and where arrows steer, the chip opens
a dialog with a checklist instead.

A facet with more than 12 values has a search field over them, which matches as `foldForSearch` does and says when nothing is found. The values chosen as it opens
stand first, and no value moves while it is open. A menu is as wide as its longest value, from 240 to 480.

With `multiple: false`, picking an unchecked value replaces that facet's choice. Picking a checked value takes it away either way.
Counts of zero can still be picked. Choices missing from the host's answer stay visible and removable, using their IDs as labels if needed.
`searchable: false` leaves out the field. A search restored from an address can still be taken away.

### Wide or folded

The bar is **wide** (the search field, the facets' chips, the count of rows, the `tools`) or **folded** (the count, then buttons with names for a screen reader).
With `folded: null` it decides by itself, as it is laid out, at every width, text size and language:

- It folds where the search field and the facets' chips do not fit in `filterLines` lines beside the count, the tools and the page's action.
- It folds in less than 600 logical pixels of its own, a phone's width, fit or not: a table there is cards, with no headers to sort by.
- A bar with no search, no facets and nothing to sort by has nothing to fold, and stays wide.
- Chips of chosen values are not counted, and the count is given the room of its longest, so choosing, typing or a number that changes turns nothing.
  Chips that do not fit go on to more lines, up to 144 logical pixels, and scroll beyond that.

`folded: true` for a table shown as cards at any width (`cardsBelow` above 600, or a choice of the person's): only the folded bar sorts. `false` never folds.
Tools that are more than a line holds take more lines, in a wide bar and a folded one.

Where a finger presses (`LookTokens.density` of a touch screen), each button of the bar, a `ToolButton` or `ToolMenu` of `tools` too, takes a press in 48 by 48
and is drawn at 40 as ever; the line is no higher for it, though chips of what holds under a folded bar come 4 lower. A pointer's buttons are as they are.

As the bar turns from one form into the other, a search field that has the focus stays: folded, it is open over the row, with its text and caret. A dialog of the
filters stays open.

- **Search** opens a field over the row. A button, Enter, Escape with nothing in it and Back close it, and the focus is back on
  the search button. Closed with a text, the text is a chip.
- **Filters** opens the facets and their chips in a shell dialog. It is marked while a value is chosen, and its name says how many.
- **Sort**, where `onSort` is given and a column of `columns` is `sortable`: a menu of those columns, the sorted one checked with
  its direction. It calls `onSort` as a header of the table does. Give it the table's `columns` and `sort`, since cards have no header.
- **`tools`**, the page's own `ToolButton`s and `ToolMenu`s, or another small widget. Wide, they stand at the end of the bar.

What holds is a line of chips under the row, only while something holds, with Clear filters where two or more do. A press on a
chip takes it away. `columns`, `sort` and `onSort` draw nothing in the wide bar, whose table has headers.
The count of rows is at the end of the line when wider. The bar and dialogs use ordinary focus traversal. `ShellReachScope` lets a remote walk them.
The table keeps its own row keys. See [ARROWS.md](ARROWS.md) for the remote's keys.

### A key that goes to the search

Give the bar a `searchFocus` of the app's own and ask it for the focus from the key: a `ShortcutTable` entry for `/`, say, with `searchFocus.requestFocus()`.
Of a folded bar the node is its search button's: the key brings the focus there, Enter opens the field, and the field then has
the node. Without a search it is the Filters button's. While rows are checked the filters are away and the node takes no focus. An app keeps one node for one bar.

Give `tableFilterEmpty(...)` to `ItemTable.empty`. When a nonempty input has no matches, it draws an `EmptyState` with a Clear filters action.
An empty input uses `empty` or the words for an empty table. Use the same `filters`, `total` and `onChanged` as the bar.

## Checked rows

```dart
TableSelection<T>({required Iterable<T> rows, required String Function(T row) rowId,
    required Set<String> selected, required VoidCallback onClear, List<TableAction<T>> actions = const []})
const TableAction<T>(String label, {required ValueChanged<List<T>> onPressed,
    bool Function(List<T> rows)? enabled})
// TableSelection<T> members
List<T> get rows;          // the checked rows that are shown
int get hiddenCount;       // checked IDs of no shown row

TableFilterBar<Run>(                       // write the type: it is not inferred from the selection's closures
  filters: filters, onChanged: changeFilters,
  facets: result.facets, shown: result.rows.length, total: result.total,
  selection: TableSelection(
    rows: result.rows, rowId: (run) => run.id, selected: checked, onClear: () => check({}),
    actions: [TableAction('Stop', onPressed: stopRuns)],
  ),
)
```

The app holds `ItemTable.selected` and updates it from `onSelected`. Give `TableSelection` the same rows, row IDs and checked IDs as the table.
`onClear` clears the entire checked set. When any checked row is shown, the bar shows the visible selected count, the app's actions and Clear selection.
The selection is drawn in the place of the filters, which keep their room: rows move as one is ticked only where the selection needs more lines
than the filters did, as with several actions on a narrow window.
**What a filter hides is never acted on**: an action and its `enabled` predicate receive only the shown checked rows, in table order.
The hidden ones stay checked, and the bar says how many there are. An ID that is no longer among `rows` counts as hidden: drop it from the set if its row is gone.
If only hidden IDs remain, the filters stay available over the hidden count and Clear selection. Clear selection clears hidden IDs too.
The app decides whether to clear after an action.

The bar and empty state read `ShellWords`. The built-in packs include English and Spanish. See [PIECES.md](PIECES.md) for the table, dialogs and `EmptyState`.
