# The look and the shell's frame

The other pieces (tabs, tables, dialogs, settings, the command palette, notices) are in `PIECES.md` beside this file, shortcuts in [SHORTCUTS.md](SHORTCUTS.md). What can be selected and copied, and how to say not, is in
[TEXT.md](TEXT.md). A list page on a phone: [PHONE_LISTS.md](PHONE_LISTS.md). A picture that fills the window, with controls and lists over it: [PICTURE.md](PICTURE.md). Copy and say so, open an address, ask before removing, a file that is there or is to be made, search:
[ACTIONS.md](ACTIONS.md). An address that follows the screen, and a stack of pages with addresses: [ADDRESS.md](ADDRESS.md).

## Look

`package:caney/look.dart` (also in `caney.dart`): one set of semantic theme values that a shell, widgets and an app's own theme draw from.

```dart
@immutable
final class LookTokens extends ThemeExtension<LookTokens> {
  const LookTokens({
    required Color bg, surface, raised, border, text, muted, accent, onAccent, success, warning, danger,
    double radius = 12, controlRadius = 8, gap = 16, padding = 12,
    VisualDensity? density,                  // null reads as VisualDensity.adaptivePlatformDensity
    Color? focus, scrim, onScrim, plate,     // focus: accent; scrim: black at 70%; onScrim: white; plate: none
  });
  factory LookTokens.fromScheme(ColorScheme scheme);
  static LookTokens of(BuildContext context);   // the theme's own extension, else fromScheme of its colour scheme
  LookTokens copyWith({...}); LookTokens lerp(LookTokens? other, double t); // == and hashCode by value
}
// package:caney/testing.dart, not in caney.dart
List<String> checkContrast(LookTokens look, {ShellLook? shell, double minimum = 4.5});
```

- `fromScheme`: `bg` is `surface`, `surface` is `surfaceContainerLow`, `raised` is `surfaceContainerHigh`, `border` is `outlineVariant`,
  `text` is `onSurface`, `muted` is `onSurfaceVariant`, `accent` is `primary`, `onAccent` is `onPrimary`, `danger` is `error`. `success` and
  `warning` are a fixed green and amber chosen by the scheme's brightness (`#1B6B2F` and `#8A4F00` on light, `#7FD68F` and `#F2B866` on dark),
  since no scheme role means them and `tertiary` and `secondary` miss 4.5:1 on some seeds.
- `density` sizes caney's tool buttons, tab strips, panel bars and menus (`compact` for a pointer, `standard` for a finger). `gap` and `padding` are for the app's own layout: caney's pieces have
  room of their own.
- No text styles: they stay in the `TextTheme`.
- `focus` is the ring around what has the keyboard focus, in every piece. `scrim` goes over a picture that may be any colour, with words and
  icons on it in `onScrim`, in light and dark alike. `plate` goes behind a picture that is not the app's (a logo drawn on nothing, or
  in white on a ground nobody knows).
- Looks in a light side and a dark one, a brand, and the person's choice of look, mode and language: `package:caney/appearance.dart`,
  [../appearance/AGENTS.md](../appearance/AGENTS.md).
- `checkContrast` gives one line per pair below 4.5:1 (WCAG 2 relative luminance, `contrastRatio`), empty when all pass: `text` and `muted`
  on `bg`, `surface` and `raised`; `onAccent` on `accent`; `success`, `warning` and `danger` as text on `bg` and `surface`. `fromScheme` of a
  light and a dark `ColorScheme.fromSeed` passes for the seeds tested. With `shell`, also: `text` and `muted` on `rail` and `bar`; `onSelected`
  and `muted` on `selected`; `accent` as text on `bg`, `surface`, `raised`, `rail`, `bar` and `selected`.
- An app or a widget package adds its own `ThemeExtension` built from these (`LookTokens.of(context)`), and never a second set of colours.
- A `ThemeExtension` must come from `package:material_ui/material_ui.dart`, as the `Theme` and `ColorScheme` do: one from
  `package:flutter/material.dart` is a different type that a `material_ui` theme does not hold, so `LookTokens.of` would not find it.

## A screen across the room: `ShellReach`

```dart
enum Steering { pointer, arrows, automatic }   // arrows: a remote or a pad; four arrows, OK and Back, no pointer and no Tab
                                      // automatic: pointer until an arrow or a key only a remote has, then arrows until a mouse or a touch (ARROWS.md)
class ShellReach {                    // equal by value
  const ShellReach({Steering steering = Steering.pointer, EdgeInsets margin = EdgeInsets.zero, double text = 1, double ring = 2});
  const ShellReach.television();      // arrows, margin 48 by 27, ring 4
  static ShellReach of(BuildContext context);   // the default where nothing was said
  ShellReach copyWith({Steering? steering, EdgeInsets? margin, double? text, double? ring});
}
class ShellReachScope extends StatefulWidget { const ShellReachScope({required ShellReach reach, required Widget child}); }
```

- The app says it once, above its `Navigator`, so that dialogs, sheets and menus have it too: `MaterialApp(builder: (context, child) => ShellReachScope(reach: ..., child: child!))`.
  It decides that it is on a television (on Android the feature `android.software.leanback`); caney does not guess. Where it cannot know, `Steering.automatic` turns by what is pressed.
  A window's own `builder` runs above that `MaterialApp`: a window needs a scope of its own.
- **With `Steering.arrows`, read [ARROWS.md](ARROWS.md)**: what the arrows and OK do in a field, the frame, rows, sliders, plots and long text, and the known limits.
- `margin` is added to `MediaQuery.padding` and `viewPadding`: what respects the safe area keeps clear of the edges a television may cut off, and grounds and pictures still reach them.
  `text` multiplies the size the person chose in the system.
- `ring` is the width of the ring around what has the focus, in every piece.
- **When the focus is marked** (by that ring, by the fill of a `SegmentedChoice`'s option, and by the focus ring of an `AppLook`'s theme): while Flutter's `FocusManager.highlightMode` says keys
  are in use (after a key, or from the start on a computer with a mouse, and not after a touch). Not a focus that moved after a press and before the next key (in a dialog that a click opened,
  too), that a hover brought in its own event, or that came to a touched screen. A press on another row of a table or a tree takes the mark, though the rows keep the focus. A focus that the app,
  a route or a screen reader moves otherwise is marked, wherever the pointer rests, and a window that is left and come back to has its mark as before. Tab, an arrow, Home, End, Page Up and Down,
  OK, Enter, Space, Escape and the menu key mark the focus that is there, and so does a letter that moves to a row of an `ItemTree`. A modifier alone and the pointer mark nothing. With
  `Steering.arrows` the focus is marked from the start and a remote's keys count, whatever they come from; after a touch the first OK or arrow only marks, but not at a text field, a terminal or
  a focus of the app's own that handles keys ([ARROWS.md](ARROWS.md)). A keyboard with a pointer acts at once.
- In an app's widget test on Android, where Flutter starts as for touch, send a key before expecting a ring.

## Shell

`package:caney/shell.dart` (also in `caney.dart`): the pieces a shell is built from, over data and callbacks. Each draws with `material_ui`, takes
its colours from `LookTokens` and `ShellLook`, says every word through `ShellWords`, works from the keyboard and to a screen reader, and has a
visible focus. They import only Flutter, `material_ui` and caney's `look.dart`; the frame also `AppWindows`, a picture's frame the look's other side (`LookSideOf`); to select and copy text,
`cupertino_ui`'s selection handles and the files' `copyText`. There is no preset and no full
screen of the window here.

### Look and words

```dart
final class ShellLook extends ThemeExtension<ShellLook> {
  const ShellLook({required Color rail, bar, selected, onSelected, double iconRailWidth = 56, namedRailWidth = 88, railWidth = 226, barHeight = 56,
      Decoration? selectedDecoration, Color? selectedIcon, EdgeInsetsGeometry railPadding = symmetric(horizontal: 6, vertical: 8),
      double? rowHeight, double rowGap = 4, double? toolIconSize, EdgeInsetsGeometry? briefPadding, TextStyle? sideTitle, sideSubtitle, sideTitleSelected, sideSubtitleSelected});
  factory ShellLook.fromLook(LookTokens look);   // rail and bar: surface; selected: a wash of the accent over surface; onSelected: text
  static ShellLook of(BuildContext context);     // the theme's own, else fromLook(LookTokens.of(context))
}
class ShellWords { const ShellWords(); static ShellWords of(BuildContext context); /* English getters and methods */ }
class ShellWordsScope extends InheritedWidget { const ShellWordsScope({required ShellWords words, required Widget child}); }
```

- `fromLook`'s `selected` is the accent at 16 % over `surface`, or thinner until `accent`, `text` and `muted` read on it at 4.5:1,
  under a pointer too. One that does not read on the faintest wash (a twentieth of that) is not waited for: `checkLook` names it.
  `ShellLook` has `copyWith`, `lerp` and value equality.
- `selectedDecoration` replaces the flat `selected` behind the rail's selected entry (a border, a gradient, a glow; the ink and the focus ring take its
  corners), and `selectedIcon` colours that entry's icon apart from its label. They are the rail's alone: `SideRow`, the palette and the phone bar keep
  `selected`. A contrast check of `onSelected` over a decoration is the app's.
- `sideTitle` and `sideSubtitle` go over a `SideRow`'s `bodyLarge` (`bodyMedium` for a pointer) in `text` and `bodySmall` in `muted`; while it is selected its colour is `onSelected`, then what
  `sideTitleSelected` and `sideSubtitleSelected` say.
- `rowHeight` is the least height of a rail entry, null: 35 for a pointer and 44 for a finger, by `LookTokens.density`; `rowGap` is the room between two, and `railPadding` is around what scrolls, and its sides around the
  entries at the foot too. A glow is cut at the edge of the scrolling part, so give it `railPadding` as wide as its blur.
- `toolIconSize` is the size of the icons in the shell's tools (`ToolButton`, `CopyButton`, `SearchField`), and what `ToolButton.iconSizeOf` answers;
  null: 16 for a pointer and 18 for a finger, by `LookTokens.density`. A button grows where it does not fit with 2 round it (above 24 for a pointer).
- `ShellWords` is replaced by extending it and overriding what the app words differently, then putting it in a `ShellWordsScope`; widgets read
  `ShellWords.of(context)`, English when there is none. Its words: `sections`, `badge(count)` ("3 new"), `resize`, `resizeHint`, `pixels(count)`,
  `paletteLabel`, `paletteHint`, `paletteNothing`, `paletteSearching`, `paletteFailed`, `paletteResults(count)`, `paletteFirst(shown, count)`, `withKeys(what, keys)`, `dismissNotice`, `noticeKind(kind)`,
  `noticesWaiting(count)`, `showControls` (a [picture](PICTURE.md) whose controls are away), `copyCommand`, `copy`, `copied`, `notCopied`, `copyRefused`, `openAddressAsk`, `open`, `cancel`, `address...`, `keepIt`, `fileThere...`, `part...`, `reloadPage`, `search`, `clearSearch`, `secret...` (of a `SecretText`, [SECRETS.md](../files/SECRETS.md)), `diff...` (of a `DiffView`, [../diff/AGENTS.md](../diff/AGENTS.md)), `selectAll`, `selectRow(name)`,
  `sortedBy(label, ascending:)`, and those of the filters over a table ([FILTERS.md](FILTERS.md)): `filters...`, `filter...`, `facet...`, `filteredRows`, `table...`, `clearTableSelection`.

### Sections and the rail

```dart
class SectionGroup { const SectionGroup({required String id, required String label}); }   // equal by id and label
class AppSection {
  const AppSection({required String id, required String label, String? tooltip, IconData? icon, Widget? symbol, SectionGroup? group,
      bool atFoot = false, bool listed = true, ValueListenable<int>? badge, bool keep = true, required WidgetBuilder main, WidgetBuilder? side,
      double sideMin = 160, double sideMax = double.infinity, ShellPanel? right, bottom, bool selectableText = true});   // an icon or a symbol
}
class SectionRail extends StatefulWidget {
  const SectionRail({required List<AppSection> sections, required String selected, required ValueChanged<String> onSelect,
      bool labelled = false, bool named = false, Widget? head, Widget? foot});
  static Key entryKey(String id);
}
```

- The rail is `ShellLook.iconRailWidth` (56) wide with icons alone, `railWidth` (226) with `labelled`. Icon entries have a tooltip (`AppSection.tooltip`, else the label), labelled ones
  only a `tooltip` given; labelled entries show the label (one line, ellipsis). A heading (`group.label`, upper case, a semantics header) stands where the group changes in the labelled rail; the icon rail has a
  divider there that a screen reader names, but none above the first group. Entries with `atFoot` sit below the others, above `foot`. `head` and `foot` are the app's slots.
- `named` (a frame's `railNames`) puts each section's name under its icon in the narrow rail, for sections a person names, which often share an icon: `labelSmall`, two lines at most,
  `ShellLook.namedRailWidth` (88) wide, wider as the person enlarges text. A name that is cut is told whole by a tooltip, on hover and on a held press.
- A section with `listed: false` has no entry in a `ShellFrame`'s rail, phone bar or More: the app shows it by its id (an address, a button of its own), and no entry
  is selected meanwhile. It is never the section shown for want of another while one is listed. (`SectionRail` itself draws every section it is given.)
- The entries above the foot are one scrolling column, built together, between `head` and the foot, which stay in place: fifty sections in a rail 400 high
  scroll and nothing overflows. The rail needs a bounded height. The selected entry is brought into view when
  it changes, by the least scroll that shows it whole; one in view does not move, and the first entry shows its heading too.
- `badge` draws a count (`99+` above 99, nothing for 0) after the label, or on the icon's top end; the entry's semantics label adds `ShellWords.badge(count)`.
- Keys: Up and Down move between entries, Home and End go to the first and last, Enter and Space choose. Tab stops only on the selected entry (the first
  when none is). A focused entry has a ring in `LookTokens.focus`, `ShellReach.ring` wide (2), while the person uses a keyboard. Each entry is one semantics node: a button
  with `selected`, its label (and the badge's words) read once, a tap, and focusable and focused as the keyboard's focus is, so a screen reader follows
  the arrow keys (in a browser the entry's element takes the page's focus). The phone bar's entries and the sign-in screen's method tabs are the same.
- Right to left mirrors the rail: the icon is at the start, the badge at the end.

### Kept alive

`KeptAlive({required bool shown, required Widget child})`: the child is built when first shown, then kept built and laid out at the full size
while `shown` is false: not painted, `TickerMode` off, no pointer, no focus (an `ExcludeFocus`), not read out, and never an `Offstage`, so a surface sized
from its constraints keeps its size. `KeptAlive.shownOf(context)` says whether the widget is in front (no `KeptAlive` above hides it).

### Breakpoints

```dart
enum ShellForm { phone, drawer, iconRail, labelledRail }
class ShellBreakpoints {
  const ShellBreakpoints({double phone = 600, double compact = 900, double wide = 1200,
      double short = 480, double? panelBeside, panelSheet});   // assert: 0 <= phone <= compact <= wide
  PanelPlacement placementFor(double width);   ShellForm formFor(double width, [double height = double.infinity]);   ShellForm of(BuildContext context);
}
```

- Below `phone`: `phone`; below `compact`: `drawer`; below `wide`: `iconRail`; from `wide`: `labelledRail`. Neighbouring numbers may be equal and that step is
  never answered: 600, 600, 840 gives no drawer, `compact` equal to `wide` no icon rail, a `phone` of 0 no phone bar, a `wide` of
  `double.infinity` icons alone at every width. Numbers that decrease are an assertion.
- A window lower than `short` (a phone on its side) has the narrow rail where its width would give the labelled one; 0 for never, and nothing changes where `compact` equals
  `wide`. It is the window's height (`MediaQuery`'s size), so a keyboard that opens changes nothing.
- `placementFor`: a panel nobody pinned lies beside the main view from `panelBeside` (`wide` when null), is a sheet from `panelSheet` (`compact` when null, never above
  `panelBeside`), and full screen below.

### Layout that is remembered

```dart
abstract interface class LayoutStore { Future<String?> read(); Future<void> write(String text); }
abstract interface class SyncLayoutStore implements LayoutStore { String? readNow(); }   // read as the ShellLayout is made
final class MemoryLayoutStore implements LayoutStore { String? kept; }
SyncLayoutStore fileLayoutStore(String path);    // a file; UnsupportedError in a browser
SyncLayoutStore browserLayoutStore(String key);   // package:caney/web.dart: the page's localStorage; UnsupportedError off the web
enum PanelSlot { right, bottom }
enum PanelPlacement { hidden, side, sheet, fullScreen, window }
class ShellLayout extends ChangeNotifier {
  ShellLayout({LayoutStore? store, void Function(Object error, StackTrace stack)? onError});
  Future<void> load();   Future<void> flush();   void reset();
  String? get section;   void select(String id);   void knowSections(List<String> ids, {bool complete = false});
  double? sideWidth(String id);   void setSideWidth(String id, double? width, {bool keep = false});
  double? paneSize(String id);  void setPaneSize(String id, double? size, {bool keep = false});   // a ListDetail's
  bool? get railLabelled;  void setRailLabelled(bool? labelled);   // null: the width decides
  bool sideCollapsed(String id);  void setSideCollapsed(String id, bool collapsed);  void toggleSide(String id);
  String? item(String id);        void setItem(String id, String? item);
  double scroll(String id);       void setScroll(String id, double offset, {bool keep = false});
  bool panelOpen(PanelSlot slot); void setPanelOpen(PanelSlot slot, bool open);      void togglePanel(PanelSlot slot);
  double? panelSize(PanelSlot slot);  void setPanelSize(PanelSlot slot, double? size, {bool keep = false});
  PanelPlacement? panelPlacement(PanelSlot slot);   void setPanelPlacement(PanelSlot slot, PanelPlacement? placement);   // null: the width decides
}
```

- One JSON text, whose form is caney's own. The app says where it lives (`LayoutStore`: a file, browser storage); `MemoryLayoutStore` keeps it for the run.
- A choice (`select`, collapse, item, open, placement, a value cleared with null) is written at once. A change made while dragging (`keep` false) notifies and is
  held; `keep: true` at the end of the drag writes it, so a drag is written once, never per frame. `setScroll` never notifies and goes with the next write or `flush`.
  A width, size or scroll that is not finite or is negative is ignored. A call that changes nothing neither notifies nor writes.
- Writes run one at a time, in order, each carrying the latest state; changes made during a write are coalesced into the next one. `flush` writes what is held and
  completes when the writes are done. Nothing is written before the text has been read: the first write reads it when nobody called `load`. A value set, or
  cleared, before that is the person's and wins over the one in the text, and the rest of the text stands. A complete list of sections given meanwhile decides once it has been read.
- A read that fails is tried once more before anything is written over the text; when that fails too, what the person chose now is written.
- A text that is not a layout is ignored, value by value: invalid JSON, another type, or a field of the wrong type leave the default for that field.
- **No size yet.** GTK draws a window's first frame at 1x1: the frame builds nothing of the app until it has more than that, once; a window made small later keeps what it built.
- **The first frame.** With a `SyncLayoutStore` the layout is what was kept as soon as it is made, and `load` has nothing to do; a `readNow` that throws is told to `onError`, asked for again before the first write, and the defaults
  stand. With any other store the first frame has the defaults until `load` has read. `browserLayoutStore` throws nothing: where the browser refuses its storage the layout is kept while
  the page is open. Each tab writes the whole text, so the last to change it is remembered.
- `fileLayoutStore` makes the file's folder at the first write, writes beside the file and renames into place, and one write after another. No file is null; one that cannot be read or written throws, to `onError`. The app
  names the path (`getApplicationSupportDirectory` of `path_provider`).
- `reset` puts the arrangement back: the rail by the width, side panes shown at their own widths, panels closed, at their own sizes, placed by the width. The section, items and scrolls stay.
- A store that throws is told to `onError` (read or write) and never thrown into a frame; the next change writes again.
- Sections may be unknown when the text is read (a server's list arrives after the first frame). `section` is the remembered one while no list was given or while it is in the
  list; otherwise the first of the list, **without** replacing what is remembered, until `knowSections(ids, complete: true)`: then a remembered section that is not in the list is replaced by
  the first and written. `select` is always remembered.

### The section in the address

```dart
class ShellRoutes extends RouterDelegate<Uri> with ChangeNotifier {
  ShellRoutes({required WidgetBuilder home, PlatformRouteInformationProvider? information});   // information: pageRouteInformationProvider()
  RouterConfig<Uri> get config;                       // for MaterialApp.router
  String? get section, item;                          // /tasks/2: 'tasks' and '2'; null for none
  Map<String, String> get query;                      // /tasks?sort=age: {'sort': 'age'}; empty for none
  void go(String section, [String? item]);            // goTo(section, item: item)
  void goTo(String section, {String? item, Map<String, String> query = const {}, bool replace = false});
                                                      // tells its listeners; an entry of the page's history in a browser
}
```

- `home` draws the app at every address, under one `Navigator`, so nothing loses its `State` as the address changes. Give `section` and `go` to `ShellFrame(section:, onSection:)`,
  and put what draws them under a `ListenableBuilder` of the routes. Off the web the address is kept in memory alone, and starts at `/`.
- An id, a query's name and its value may be any text: they are escaped, but an entry with an empty name is not kept. An address a person typed that is no text reads as null, its query as empty, and one that names nothing is the app's to answer: `ShellFrame` shows its first section.
- The query is kept by a link to the address (`pageLink('/tasks?sort=age')` with `AppLink`), over a reload and by Back. Each call says the whole address: `go` and `ShellFrame`'s choices drop the query. Another query is another entry of the history; the same one in another order is not. Of a name written twice the last counts.
- `replace: true` puts the address in the place of the entry shown, so Back does not come to what was there: for a filter as it is typed, or an address that was only a way to another. It needs no `BuildContext`.
- For addresses of another form (more parts, a name more than once), an app that keeps what it shows itself, or pages one over the other: `ScreenAddress` and `PageStack`, [ADDRESS.md](ADDRESS.md). `dispose` it with the app.
- Made after `WidgetsFlutterBinding.ensureInitialized()`, else a `StateError` says so.

### Frame and panels

```dart
class ShellFrame extends StatefulWidget {
  const ShellFrame({required List<AppSection> sections, required ShellLayout layout, ShellBreakpoints breakpoints = const ShellBreakpoints(),
      String? section, ValueChanged<String>? onSection,   // given together, or neither
      Widget? topBar, Set<ShellForm> topBarOver = const {}, List<Widget> strips = const [], Widget? railHead, railFoot,
      ShellPanel? right, bottom, Widget? dock, statusBar, ShellNotices? notices, Widget? over,
      ShellFrameController? controller, Widget Function(BuildContext context, Widget child)? wrapWindow,
      int phoneBarCount = 4, double sideWidth = 280, double dividerStep = 16, bool drawerIcons = false, bool railNames = false, bool selectableText = true});
  static ShellFrameControl of(BuildContext context);   static Rect areaOf(BuildContext context);
  static const Key sideDividerKey;   static Key panelDividerKey(PanelSlot slot);   // for tests: the frame's ResizeDividers
  static const Key phoneBarKey;                                                       // for tests: the bar shown on a phone
}
class ShellFrameController { ShellFrameControl? get frame; }       // for what is above the frame; null while none is built
abstract interface class ShellFrameControl {
  ShellForm get form;   bool get canFoldRail;   void toggleRail();   // labels or the narrow rail, remembered
  String? get section;   void select(String id);
  bool get hasNavigation;   void openNavigation();   void closeNavigation();   // the drawer
  PanelFocus get focus;   void setFocus(PanelFocus focus);
  PanelPlacement? placement(PanelSlot slot);   PanelPlacement? pinned(PanelSlot slot);
  bool get canOpenWindows;   bool canOpenWindow(PanelSlot slot);   void openWindow(PanelSlot slot);   void place(PanelSlot slot, PanelPlacement? placement);   void closePanel(PanelSlot slot);
}
enum PanelFocus { none, main, right, bottom }
class ShellPanel {
  const ShellPanel({required String title, required WidgetBuilder body, double size = 360, minSize = 200, maxSize = double.infinity,
      double maxShare = 1, bool keep = true, bool atStart = false, bool underMain = false, Widget? leading, TextStyle? titleStyle,
      Widget Function(BuildContext context, Widget controls)? header, ShellMenuItems? menu, Map<LayoutButton, String> shortcuts = const {},
      bool windowed = true, String? windowTitle, Size windowSize = const Size(480, 640), bool selectableText = true});   // size: a right panel's width, a bottom one's height
}
enum LayoutButton { menu, window, place, fill, close }   // menu: the app's entries, the window and the placements in one
class LayoutControls extends StatelessWidget {
  const LayoutControls({required PanelSlot slot, Set<LayoutButton> buttons = const {menu, fill, close}, Map<LayoutButton, String> shortcuts = const {},
      ShellMenuItems? items});
}
```

- **Form.** `breakpoints` decide: the labelled rail from `wide`, the icon rail from `compact`, a drawer below it (the labelled rail and, under it, the
  section's side pane), and below `phone` a phone bar. The section's `main` is in a `KeptAlive`, or is disposed when another
  is chosen where `AppSection.keep` is false; its `side` lies beside it in a `SplitPane` with a divider
  (`ShellWords.resizeSide`; width by section, `ShellLayout.sideWidth`, collapsed by `sideCollapsed`). The drawer is opened by the app's top bar through
  `ShellFrame.of(context).openNavigation()` when `hasNavigation` (and by the edge swipe). A choice in the side pane closes it where the app calls `closeNavigation()`, which does
  nothing while no drawer is open, so it needs no question first: the frame cannot tell a choice from a filter or an unfolding there. A section of the rail with no side pane closes it by itself. On a phone the side pane is in the drawer, so it stays one
  gesture away and the main view keeps the width. Fewer than two sections: no rail and no phone bar, unless the rail has `railHead` or `railFoot`.
  `toggleRail()` folds the rail or unfolds it, for a button the app draws (in `railHead`, say): `ShellLayout.railLabelled` wins over the width wherever there is a rail, and `form` says
  what is drawn. A window lower than `ShellBreakpoints.short` keeps the narrow rail (`canFoldRail` false there), and the choice comes back with the height.
  `drawerIcons`: where the section has a side pane, the drawer holds the icon rail beside it, and the pane has the whole height.
- **Phone bar.** The first `phoneBarCount` sections (those `atFoot` last) and More, which opens the rest in a sheet as a labelled rail, with groups,
  at-foot entries, `railHead` and `railFoot`; More has the sum of the `badge`s of the sections it opens; More is selected while the section shown is not in the bar. When the sections fit with one more and the rail
  has no head or foot, there is no More: it would take that section's room. A test finds the bar by `ShellFrame.phoneBarKey`, an entry by its
  words inside it, and reads the one shown from the semantics: `expect(tester.getSemantics(entry), isSemantics(isSelected: true))`.
- **Routes and the dock.** The sections' part has a `Navigator` of the frame's own: `Navigator.of(context).push` from a section covers that part only,
  under the bars, the rail, the panels and the dock, and choosing a section takes those routes away; a route on the app's root navigator
  (`rootNavigator: true`, a dialog) covers the whole window. `dock` lies along the bottom, above the status bar, and above the phone bar on a phone; it
  keeps its `State` through a change of section, width, form or `topBarOver`, and stays usable while a route is pushed in the frame. Null takes no room, and
  nor does a dock that draws nothing, so one that comes and goes may stay in place.
- **Bars and safe areas.** `topBar` across the top, `strips` full width under it, `statusBar` at the very bottom (above the phone bar). Each safe area is
  counted once in every form: the top by the top bar, or the first strip, or the sections when there is neither; the bottom by the last bar. With
  `topBarOver` containing the form, the bar lies over the sections, which draw from the top with its height added to their `MediaQuery` top padding.
  The notices (`notices`, or a queue of the frame's own; `ShellNotices.of` finds it) are drawn above the dock, the status bar and the phone bar, and above a
  bottom panel that lies under the main view. A drawer that has nothing to hold any more closes.
- **Panels.** `right` and `bottom` are open as `ShellLayout.panelOpen` says. Placement is `ShellLayout.panelPlacement` when the person pinned one,
  else by width (`ShellBreakpoints.placementFor`): `side` (beside the main view, sized by a divider within `minSize`, `maxSize` and `maxShare` of the frame, and
  remembered by `panelSize`), `sheet` (over the frame on a scrim; Escape or the scrim closes it), `fullScreen`. The body keeps its `State` between those and through a change of width. Under a sheet the
  frame takes no focus; under a full-screen panel it is not drawn either. Each panel's header holds its `LayoutControls`: a menu (`ShellPanel.menu`'s
  entries of the app, read at the press; out to a window, where `AppWindows` has them; the placements, `ShellWords.panelPlacement`), take the work area and give it back (beside the main
  view or a sheet), and close. In a window the bar has the app's entries and the button that brings the panel back.
  `leading` is a picture before the title, no higher than the bar (a screen reader hears `title` alone), `titleStyle` what is different in the title's text, and
  `shortcuts` the keys the app bound, for the tooltips of the bar's buttons.
  `ShellPanel.header` draws the bar instead, given those buttons (in a window, the one that brings the panel back): the app's tabs, for one. A bar may draw
  its own `LayoutControls` with other `buttons` (`window` and `place` are the buttons of what is in the menu); `shortcuts` puts the keys the app bound in a button's tooltip
  (`ShellWords.withKeys`) or beside the menu's entry. `windowed: false` keeps a panel from going out to a window: no entry, and `openWindow` does nothing.
- **On a narrow window.** Where the width makes a panel full screen, one that was not opened there does not cover the window. One remembered as open (read by the layout) waits: `ShellLayout.panelOpen` is
  false, its button opens it at the first press, and it lies beside the main view as soon as there is room; it stays remembered all along. One beside the main view as the window narrows goes away the same way,
  with its body's `State`, and is back when the window is wide; but when the focus is in it, when it has the whole work area, or with `keep: false`, it stays and is full screen, so nobody loses the field they type in. A
  sheet becomes full screen. `setPanelOpen` before the first frame is a call to open it, and does; a panel pinned `side` stays beside.
- **Kept panels.** A panel's body is built when first shown and stays built, at the size it would be shown at (the frame's on a phone), while the panel is closed or another section is shown: not painted, its
  tickers off, `KeptAlive.shownOf` false. `ShellPanel.keep: false` disposes it.
- **A section's own panels.** `AppSection.right` and `bottom` are shown in place of the frame's while the section is, each with a body of its own; whether a slot is
  open, its size and its placement are one for every section. One out in a window stays there while other sections are shown. They go with a section whose `keep` is false.
- **Under the main view.** `ShellPanel.underMain` puts a bottom panel under the main view alone, with the section's side pane at its full height beside both.
- **At the start.** `ShellPanel.atStart` puts the right panel between the rail and the section (its sheet at the start edge), taking room from it as at the end; its
  body keeps its `State` when the app changes this.
- **`PanelFocus`.** `setFocus(right)` gives the right panel the whole work area (rail and bars stay), `main` the main view, `bottom` the bottom panel;
  `none` gives back each size to the pixel. The panel's bar and body keep their `State`, and what had the focus in it has it still, as when a
  panel goes from beside to a sheet. It is not remembered: opening or closing a panel ends it, so a
  shortcut that opens one while the main view is alone shows it. A panel takes it while it is beside the main
  view or a sheet over it; asked of any other, `setFocus` does nothing.
- **A window.** `openWindow` calls `AppWindows.open` in the click itself (`windowTitle`, `windowSize`); when that answers null the panel is shown
  where it would be without a window (its pin stays) and a notice says `ShellWords.windowRefused(lastRefusal)`, with `tryAgain` where the browser blocked it. An app that opens
  windows of its own may say the same words.
  On desktop an opening asked in a frame waits for that frame to end. Closing or placing the panel, on the frame or its `ShellLayout`, cancels the request; selecting another section cancels it for a section's own panel.
  While it is out the frame gives its room back; the window has the app's theme, localizations, words and direction, an `Overlay` of its own, a `Navigator` for its dialogs and menus, under it what `wrapWindow` puts around the panel
  (the app's own inherited widgets, read from the frame's context and asked again when they change), its own `ShellNoticesScope` and `NoticeView`, and a
  button (`ShellWords.panelBack`) that closes it. Closing the window brings the panel back as it was placed before; closing the panel, or an app that
  no longer gives it, closes the window.
  The body goes out and comes back with its `State` (its scroll, what was typed, the focus as the window gives it): it is one widget moved between two views
  of the app. A field of it loses the focus first and is moved one frame later, since its handles and menu belong to the old view; in a browser the autofill forms of
  the page are forgotten then too (`TextInput.finishAutofillContext`), as the engine would give the field back the one in the old window's page. A body that
  holds a platform view keeps it (the engine appends its nodes to the other view's host as it draws): a `PictureSurface` there is
  measured in `tool/browser_test/playback.mjs` (`lib/src/playback/AGENTS.md`); another platform view was not tried. A panel remembered as `window` opens none at start (a
  browser opens one only in a click): it is shown as the width decides, with the button that sends it out, and the remembered choice stays until the
  person makes another.
- **`over`.** Drawn over all the frame draws but the notices, under its sheets and drawer, taking only the pointers its own children take: a panel that floats or docks on
  the left is the app's, there. It is given the frame's whole size; a `Positioned` given as `over` itself is placed in the frame, and one below another widget
  (a `Builder`, say) needs a `Stack` of its own. `ShellFrame.areaOf(context)` is the work area (beside the rail, between the bars) in its coordinates.
- `ShellFrame.of` answers in the dialogs, sheets and menus asked for inside the frame, in the phone's More and in a panel's window too. So do `ShellWords.of` and `ShellNotices.of`
  in what the app's navigator draws (a panel's window has a queue of its own).
- **What is built again.** A widget that calls `ShellFrame.of` is built again when something `ShellFrameControl` answers has changed, and not at each build of the frame. A step of a
  divider's drag builds nothing of the sections, the panels or the bars, and its end builds the frame once; `layout` tells its listeners each step, so a widget that draws with `sideWidth` or `panelSize` listens to it.
- **Remembered.** Only through `layout`, by section; the frame never calls `load` and draws at once, following the layout when it has been read. With
  `section` and `onSection` the app owns the section (from the address, say): the frame shows it, calls `onSection` on a choice, and neither reads nor writes
  `ShellLayout.section`; an unknown one shows the first section.
- **From above.** What is bound around the frame (shortcuts, a menu bar) reaches it through `ShellFrame(controller:)`. At start the frame holds the focus itself, so a
  shortcut bound above it works before any click.
- **Keys.** Back (the key or the gesture) closes the drawer, a sheet or a full-screen panel, then asks a route in the frame (its `PopScope` may refuse) or the section shown (a `PopScope` or `BackHandler` in it), before the app's own routes. Tab runs
  bar, rail, side, main, right, bottom, dock, from the bar at start; Tab stays in a sheet or a full-screen panel. Right to left mirrors the frame.
- **Screen reader.** Every part of the frame is read out in every form; a route pushed in the main view hides that view alone; under a sheet or a full-screen
  panel nothing is; a closed panel is not. The main view is a semantics container of its own, since a route's barrier silences what was painted before it.
  A panel's body forgets its old place in the semantics tree when it moves to another (`test/shell/semantics_test.dart`).
- Words: `more`, `windowRefused(why)`, `tryAgain`, `resizeSide`, `resizePanel(title)`, `panelMenu`, `panelWindow`, `panelBack`, `panelPlace`, `panelPlacement(placement)`, `panelFocus`,
  `panelRestore`, `panelClose`. Goldens: `flutter test test/shell/frame_golden_test.dart --update-goldens` (`test/goldens/shell_*.png`).
- Tests: `flutter test test/shell`, and the same in Chrome, but the goldens: `flutter test --platform chrome test/shell_web_test.dart`.
- What was measured, and where: `tool/browser_test/MEASURED.md`, "Frame and panels".
