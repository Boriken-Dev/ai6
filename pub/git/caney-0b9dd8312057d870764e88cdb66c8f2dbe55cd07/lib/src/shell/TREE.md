# The tree

`ItemTree` (`package:caney/shell.dart`): items one inside the other, to open, close and choose from: folders and hosts in a side pane, or a document of tens of thousands of rows.
The app gives the items and what each row shows; opening, the keys, the scroll and what a screen reader is told are the tree's.

```dart
class ItemTree<T> extends StatefulWidget {
  const ItemTree({
    required List<T> roots,
    required List<T>? Function(T item) children,          // nothing in it: no arrow; null: not known yet, load is asked as it opens
    Future<List<T>> Function(T item)? load,
    required String Function(T item) itemId,              // no two in the tree have the same
    required String Function(T item) name,                // read to a screen reader, found by typing, and the title without a row
    TreeRow Function(BuildContext context, T item)? row,
    String? label,                                        // the tree's name for a screen reader
    String? selected, ValueChanged<T>? onSelect,          // without onSelect a press opens and closes
    ValueChanged<T>? onOpen,                              // a double press, or Enter on the selected row
    TreeController? controller, bool Function(T item)? startsOpen,
    String filter = '', String Function(T item)? searched, // searched: what filter looks in; the name without
    FutureOr<List<ShellMenuItem>> Function(T item)? menu,
    Object? Function(T item)? drag, bool selectableText = true,
    EdgeInsets padding = EdgeInsets.zero, bool scrolls = true,
  });
}
class TreeRow { const TreeRow({Widget? leading, Widget? title, String? subtitle, List<Widget> trailing = const []}); }
class TreeController extends ChangeNotifier {
  TreeController([Map<String, bool> turned]);
  Map<String, bool> get turned;                           // what was opened and what was closed, by id: to keep
  void open(String id); void close(String id);
  void show(String id, {Iterable<String> within});        // opens what it is in and scrolls to it
  void reload([String? id]);                              // asks load again, for one item or all
}
```

- **Choosing and opening are two things.** A press on a row, Enter and Space choose it; the arrow at its start opens it. Without `onSelect` there is nothing to choose, and a press opens and closes.
- **`onOpen`**, beside `onSelect`: a second press on the row soon after the first, with a mouse or a finger, and Enter on the row that is `selected`. The first press chooses at once, without waiting for
  a second; the second does not choose again. The arrow and the buttons are not the row. A screen reader has an action for it (`ShellWords.treeOpen`), but in a browser none: have it in a button or the menu too.
- **By id.** What is open, `selected`, the keyboard's place and the scroll stay with an item's id when the app gives new data. When the row the keyboard is at goes, the
  one that took its place beside the others has the keyboard, or what it was in. An item is open as `startsOpen` says until the person or the controller turns it; `turned` has only those, so a new folder opens as the others do. It keeps the ids of items that are gone, on
  purpose: one that comes back is as it was left. An app that saves it leaves out those it no longer has.
- **The items are read whenever the tree is built**: `children` is called for each row that shows. Keep the lists (`late final`) where making them costs. `row` is called for the rows in view.
- **What is asked for.** An item whose `children` are null has an arrow; as it opens, `load` is asked, once, and the tree keeps the answer. Until it comes there is a row that says so, and when
  nothing is in it one that says that. A `Future` that fails gives a row with the reason (`ShellWords.treeFailed`, by default the error's text: throw one a person can read, or word it there) and
  a button that asks again, as Enter on that row does; nothing is asked again by itself, but a folder closed and opened after a failure is. An answer for what was closed or is gone is dropped.
  A sync list and null may be mixed: give null only for what the app does not have.
- `controller.reload()` asks again for what is open, which stays until the answer; what is closed is asked for as it opens.
- **A folder of very many files** can give a first part and a row for more. The row's id has the count in it, so that the keyboard is at the first new row after the answer; the scroll stays.

  ```dart
  load: (folder) async {
    final most = _most[folder.path] ?? 500;
    final files = await host.list(folder.path, most: most + 1);
    return files.length <= most ? files : [...files.take(most), More(folder.path, most)];   // its id: '${folder.path}/more $most'
  },
  onSelect: (item) {
    if (item is! More) return setState(() => _selected = item.path);
    _most[item.folder] = item.most + 500;
    _tree.reload(item.folder);
  },
  ```
- **The filter.** `filter` is what the person typed in a field of the app's. An item shows when all its words are in `searched(item)`, in any case and order, or when something in it shows; what
  is in an item that matches shows too. What holds a match is open, the person can close it, and when `filter` is empty again the tree is open as it was: `turned` never has what a filter opened.
  Only what is known is looked in, and nothing is asked for: while an item's children are not known a row at the end says so. With no match a row says that.
- **A row** is the look of a `SideRow`: an icon, a title and a second line. `title` may be any widget, of any height: a `Text` with `maxLines: 6` and spans of several colours. Icons and text of
  the row are not read to a screen reader: it hears `name` and `subtitle`, so what else matters belongs in `name`. The buttons in `trailing` are nodes of their own.
- **Keys.** One Tab stop; Tab goes on to the buttons of the row the keyboard is at. Up, Down, Home, End, Page Up and Page Down go through the rows. Right opens, then goes to the first inside;
  Left closes, then goes to what the row is in; right to left they are turned. `*` opens all beside the row. Typing goes to the next row that begins so, and one letter again to the next of those.
- **The menu** (`menu`) opens by the right button, a held finger, the menu key and Shift+F10, and by an action of a screen reader (`ShellWords.openMenu`).
- **Dragging a row out.** What `drag` gives is the data for a `DragTarget` in the same window, by a mouse or a pen. A finger scrolls: have an entry in the menu for the same.
  Rows are not moved inside the tree by a drag.
- **`selectableText`**: a mouse drawn over the rows selects their text and Ctrl+C (Cmd+C) copies it, a line for each row; a press is still the row's, and a drag of a row that `drag` carries is the carrying ([TEXT.md](TEXT.md)).
- `controller.show(id)` looks for the item in what is known; with `within`, the ids of what it is in, it does not look, opens them one after the other as they come, and shows the item then,
  unless the person pressed a key or a row before. It moves the keyboard's place and not the focus.
- `scrolls: false` is for a short tree in a page that scrolls: all its rows are built.
- `children` that are empty for all roots, or no roots, draw nothing: show an `EmptyState` in its place.

## Many rows

- What is open is walked through whenever the tree is built or something opens or closes, and all items that are known for each letter of the filter: `children` and, for the filter,
  `searched` are called once for each, `itemId` for each that shows. An arrow key asks for nothing and builds two rows. With very many items give the filter once the person pauses.
- Two items with one id, and children without an end (a link to what holds it), fail with words in debug: at the second item with an id, or 500 levels down. A release build goes no
  further down.

## What a screen reader is told

Flutter's semantics has no role for a tree or its items, and no level, count or place in a set (`SemanticsRole`, at Flutter c0205700). So the tree is a list of buttons, and says the rest in words an app
translates: `ShellWords.treeRow`, by default "Atlas, level 2, 1 of 2, closed". It counts the items beside each other, not the rows that are built. The rows for what is on its way, failed or is
empty are live regions.

| | Web | Windows | macOS | Linux | Android | iOS |
| --- | --- | --- | --- | --- | --- | --- |
| A list and its items | `role="list"`, `listitem` | no | no | no | no | no |
| Name, level, place, open or closed, in words | yes | yes | yes | yes | yes | yes |
| The row chosen | `aria-current` | yes | yes | yes | yes | yes |
| The arrow's state besides its name ("Open Atlas") | `aria-expanded` | yes | no | no | yes | no |

The web's column was looked at in Chrome, Edge and Firefox (`tool/browser_test/MEASURED.md`); the others are what the engine's sources pass on, and none is a trial with a screen reader.
