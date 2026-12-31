# A file shown, and finding words in it

`package:caney/viewers.dart`, **not** in `caney.dart`: it brings the Markdown reader and the code lexer.

## A file

```dart
FileView(name: 'notes/plan.txt', bytes: bytes)          // bytes, or text:, of a file the app read
```

```dart
class FileView extends StatefulWidget {
  const FileView({
    required String name, Uint8List? bytes, String? text,   // bytes or text
    int? size, String? mimeType, bool cut = false,          // the whole size in bytes where only a part was read
    VoidCallback? onRest,                                    // "Read the rest"
    int? line, String? section, bool follow = false,
    List<FileKind> kinds = const [],
    String? Function(String type)? chosen, void Function(String type, String kind)? onChoose,
    List<ShellMenuItem> actions = const [],                  // "Open", "Save"
  });
}
class ViewedFile {                                           // what a kind is given
  ViewedFile(String name, {Uint8List? bytes, String? text, int? size, String? mimeType, bool cut = false});
  String get name; Uint8List? get bytes; int? get size; String? get mimeType;
  bool get cut;  int get read;                               // cut also where size is more than what is here
  String get extension;                                      // 'md', lower case, without the dot
  String get type;                                           // its MIME type
  String? get text;                                          // null for what is not text
}
```

- **Nothing is opened, run or fetched.** The name is shown and its ending read; the bytes are what the app gave.
- **What it is** comes from its first bytes (PDF, zip, gzip, pictures), then `mimeType`, then the name, then how the text begins (a diff, JSON). `application/octet-stream` and `text/plain` say nothing.
- **Text** is UTF-8, or UTF-16 with its mark. Bytes with a zero, many control characters or much that is no UTF-8 are no text, and get details: name, type, size and the `actions`. A PDF gets those.
- It fills its room and scrolls itself, so it needs a bounded height. Two files of one name are told apart by a `key`.
- **In part** (`cut`, or `size` above what is here) says so above the file, with `onRest` as "Read the rest". Not above the details, which show nothing of the content.
- `actions` with an icon are buttons with it in the bar; each runs in the click itself.

### The text

- Lines are numbered. Only the rows in view are laid out and coloured, so a file of many megabytes and a line of one open at once. A line past 2,000 code units is drawn in pieces: a piece has no
  number and is copied without a break.
- **The selection is the viewer's own**, by places in the text: it stays when its rows scroll away, and select all and copy give the text as it is, with its own line endings. Mouse (drag,
  Shift+click, double and triple click), a held finger, Ctrl+C, Ctrl+A, Escape, and the menu. The copy button copies the selection, or all.
- Characters that hide are shown as `<U+202E>`; what is copied is the file's.
- **Wrap** is a button. Without it the lines scroll sideways and the numbers stay.
- `line` (from 1) is marked and brought to the middle, again when the value changes. `follow` stays at the end of a text that grows, until the person scrolls up; a button goes back.
- With a remote (`Steering.arrows`) the arrows scroll; the text takes the focus as it appears.
- Code is coloured by the name, the type or how it begins (`lexLine`). Far from what was coloured, the lexer begins 300 rows above.
- Tests: `test/viewers_text_test.dart`.

### Markdown

- A file of the type `text/markdown` opens drawn (`Preview`), by the reader of `markdown.dart`, code in colours; `Source` is one press away.
- **Contents** lists the headings and goes to one. `section` opens at a heading, by its anchor as GitHub makes it (`usage-and-keys`, `-1` for the second of a name, with or without `#`) or
  by its title; a link to `#anchor` in the file goes there too. Other links are as in the reader with no `onLink`.
- Under 32 KiB every block is built, so a selection keeps all of it; above that only those in view are, and a selection loses what scrolls far away. **Copy all** and `Source` have the whole text.
- Over 512 KiB of text it is not drawn: the page says so, with the source.
- Tests: `test/viewers_markdown_test.dart`.

### A diff

- A file of the type `text/x-diff` with a hunk or a git header in it opens as its changes (`Changes`), by `DiffView`: folded runs, the way from change to change, wrap, and search through
  the folded lines too. **Copy all** and `Source` have the text as it is: a selection in the changes is of the lines as drawn.
- It is read to 1 MiB and 20,000 lines; past that the view says so, and `Source` has all.
- Tests: `test/viewers_diff_test.dart`.

### A picture

- Bytes of a PNG, JPEG, GIF, WebP, BMP, AVIF or HEIF open as the picture, by `AppPicture`: fitted in the room and never enlarged to fit. **Actual size** is one pixel of the picture to one of the screen.
- Zoom in and out (to 16 times) by the buttons, the wheel, a pinch and `+` `-`; `0` fits, `1` is actual size, a double tap or a remote's OK turns between the two. A drag and the arrows move it.
- What the default `PictureLimits` refuse, and what cannot be read (a file cut off), says why, with the `actions`. A JPEG that lies on its side by its EXIF is measured as it is drawn.
- An SVG is shown as its source. Tests: `test/viewers_picture_test.dart`.

### A table

- A CSV or TSV file (`text/csv`, `text/tab-separated-values`) opens as a table (`Table`): the first row held above, numbers at the start, one line a row. A CSV's separator is a comma, a
  semicolon or a tab, by its first line. Quoted cells hold separators, line ends and doubled quotes.
- One cell is current, by a press or the arrows (Home, End, Page Up and Down, Ctrl+Home and Ctrl+End), and its whole value stands below with a button that copies it. Ctrl+C and the menu
  copy it; **Copy all** the file's text.
- Search goes through every cell and brings the match into view, down and across.
- **Bounds**: 200,000 cells and 100 columns are read. The page says what is left out, with the source. A cell draws 200 code units, the value below 20,000.
- Tests: `test/viewers_table_test.dart`.

### A tree

- JSON, YAML and TOML (`application/json`, `application/yaml`, `application/toml`) open as a tree (`Tree`), an `ItemTree`: its keys, menu and words for a screen reader. YAML's documents are a list.
- The chosen value stands below with its place (`$.hosts[0].name`) and a button that copies it; the menu of a row copies the value (what holds others as JSON) or the place.
- Search goes through every value, opens what a match is in and brings it into view. **Copy all** copies the file's text.
- **What is not a tree.** A file cut off is its text. A JSON that does not read as one (with comments, say) opens as its source. A YAML or TOML that does not says why, with the source.
- **Bounds**: JSON to 8 MiB, YAML and TOML to 1 MiB; 1,000 values of each list or map and 100 levels become rows. The page says what is left out, with the source. Search looks at 100,000 rows. A YAML whose values name each other (`*a`) to more than 1,000,000 is not made a tree.
- `package:yaml` and `package:toml` are loaded as a file of theirs is first shown (deferred), so a page that shows none does not download them.
- Tests: `test/viewers_tree_test.dart`.

### An app's own kind

```dart
class FileKind {
  const FileKind({
    required String id,                                      // what the person's choice is kept as
    required String Function(BuildContext context) label,    // its name in the switch
    required bool Function(ViewedFile file) shows,           // whether it can
    required Widget Function(BuildContext context, ViewedFile file, FileViewing viewing) build,
    bool Function(ViewedFile file) opens,                    // false: offered, not opened with; true by itself
  });
  static const FileKind markdown, diff, picture, table, tree, text, details;   // each's id is its name
  static const List<FileKind> standard;
}
class FileViewing {                                          // what a kind's build is given
  FindController get find;                                   // attach a FindSource: the bar is offered
  ValueNotifier<List<Widget>> get tools;                     // the kind's buttons; set after a frame
  void Function(String kind) get show;                       // not told to onChoose
  int? get line;  String? get section;  bool get follow;  List<ShellMenuItem> get actions;
}
```

The app's kinds are tried before caney's, and one with the id of one of caney's takes its place. The first that `opens` a file shows it, unless the person chose another: `onChoose` tells the app,
which keeps it by type and gives it back by `chosen`. A `line` opens the source where the usual kind shows no lines, and a `section` the preview.

`kinds` may be another list while a file is open (an extension come or gone). The kind shown stays, at its place; a new one is offered in the switch, and takes over where it is the one the person
chose, or where only the details were shown. One taken away gives way to the next that fits. Tests: `test/viewers_kinds_test.dart`.

## Finding

```dart
final search = ListFind(length: () => rows.length, text: (row) => rows[row],
    reveal: (row, nth) => scrollTo(row));                          // an app's own list
FindBar(find: search, onClose: () => setState(() => _finding = false));
// each row:
ListenableBuilder(listenable: search, builder: (context, _) => FindMarked(
    query: search.query, current: search.currentIn(row), reveal: search.shows, child: Text(rows[row])));
```

```dart
class FindQuery { const FindQuery(String text, {bool matchCase = false}); Iterable<(int, int)> matches(String within); }
abstract class FindSource extends ChangeNotifier {       // what a FindBar searches
  FindQuery get query;  void search(FindQuery query);    // an empty query takes the marks away
  int get count;  bool get more;  bool get busy;
  int? get current;  void show(int index);               // from 0
}
class ListFind extends FindSource {
  ListFind({required int Function() length, required String Function(int row) text,
      required void Function(int row, int nth) reveal, int most = 10000});
  int? currentIn(int row);                               // for FindMarked
  int get shows;                                         // goes up at each show: FindMarked's reveal
  void changed([int from = 0]);                          // rows from `from` are others: looked in again
}
class FindController extends FindSource {                // given to a viewer of caney's
  bool get attached;  void attach(FindSource source);  void detach(FindSource source);
}
class FindBar extends StatefulWidget {
  const FindBar({required FindSource find, VoidCallback? onClose, FocusNode? focusNode, bool autofocus = true});
}
class FindMarked extends StatelessWidget {
  const FindMarked({required FindQuery query, int? current, Object? reveal, required Widget child});
}
```

- **Matching.** Without `matchCase`: any case and without the marks of Latin letters (`foldForSearch`), so "camion" finds "Camión". With it: only what is written the same.
- **A long list** is looked through by pieces of 128 KiB of text, with a frame between them; the bar shows the count as it grows, with `+`.
- **Bound.** `most` matches are counted (10,000); the bar then says "of 10,000+".
- **The bar.** "2 of 7"; Enter and F3 go on, Shift+Enter and Shift+F3 back; round at the ends. A button for match case. Escape closes and gives the focus back to what had it, and the marks go. With no
  `onClose` there is no close button and Escape empties the field. The first match is gone to as it is found. Under 440 wide the count and buttons are on a second line.
- **`FindMarked`** paints over whatever text its child draws, so a row needs no spans of its own. `current` counts through all the text under it, and is scrolled into view, sideways too, each time
  `reveal` changes. Keep what is not text of the thing searched (a number, a marker) outside it.
- Words: `ShellWords.findHint`, `findNext`, `findPrevious`, `findClose`, `findCase`, `findMatches`, in English and Spanish.
- Tests: `test/viewers_find_test.dart`.
