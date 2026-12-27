import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart'
    show CustomSemanticsAction, SelectedContent;
import 'package:flutter/semantics.dart' show SemanticsRole;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'id_rows.dart';
import 'reach.dart';
import 'shell_look.dart';
import 'shell_words.dart';
import 'side_pane.dart';
import 'tool_button.dart';

/// What is open in an [ItemTree], by the items' ids, so that it stays when the data is read again.
class TreeController extends ChangeNotifier {
  TreeController([Map<String, bool> turned = const {}]) : _turned = {...turned};

  final Map<String, bool> _turned;
  (String, Set<String>)? _shown;

  /// What is to be asked for again; null for all that was.
  final _again = <String?>[];

  /// What was opened (true) and what was closed (false); any other item is as [ItemTree.startsOpen] says. To be kept and
  /// given back to the constructor.
  Map<String, bool> get turned => Map.unmodifiable(_turned);

  void open(String id) => _turn([id], true);
  void close(String id) => _turn([id], false);

  bool _turn(Iterable<String> ids, bool open) {
    var changed = false;
    for (final id in ids) {
      changed = _turned[id] != open || changed;
      _turned[id] = open;
    }
    if (changed) notifyListeners();
    return changed;
  }

  /// Asks [ItemTree.load] again for what is in the item [id], or in all that were asked; what shows stays until the answer.
  void reload([String? id]) {
    _again.add(id);
    notifyListeners();
  }

  /// Opens what the item [id] is in, scrolls it into view and puts the keyboard's place there, without the focus. [within]:
  /// the ids of what it is in, needed where some of it is still to be asked for: the item is shown once it came, unless
  /// the person goes elsewhere before.
  void show(String id, {Iterable<String> within = const []}) {
    _shown = (id, {...within});
    notifyListeners();
  }
}

/// What a row of an [ItemTree] shows after its arrow.
@immutable
class TreeRow {
  const TreeRow({
    this.leading,
    this.title,
    this.subtitle,
    this.trailing = const [],
  });

  final Widget? leading;

  /// Drawn in place of the item's name: of any height and colours. A screen reader is told the name.
  final Widget? title;
  final String? subtitle;

  /// Buttons at the row's end.
  final List<Widget> trailing;
}

/// Items one inside the other, to open, close and choose from.
///
/// One Tab stop: the arrow keys go through what shows, and open and close it. Rows are built when they are seen.
class ItemTree<T> extends StatefulWidget {
  const ItemTree({
    super.key,
    required this.roots,
    required this.children,
    required this.itemId,
    required this.name,
    this.row,
    this.label,
    this.selected,
    this.onSelect,
    this.onOpen,
    this.controller,
    this.startsOpen,
    this.load,
    this.filter = '',
    this.searched,
    this.menu,
    this.drag,
    this.selectableText = false,
    this.padding = EdgeInsets.zero,
    this.scrolls = true,
  }) : assert(
         drag == null || !selectableText,
         'a row that can be dragged has no text to select',
       );

  final List<T> roots;

  /// What is in an item; with nothing in it the item has no arrow, and with null it is not known yet: [load] is asked as
  /// it opens. Called for each row that shows, whenever the tree is built, so keep the lists.
  final List<T>? Function(T item) children;

  /// Brings what is in an item whose [children] are null. The tree keeps the answer, and shows that it is on its way, that
  /// it is empty, or why it failed with a way to try again. An answer for an item closed meanwhile is dropped.
  final Future<List<T>> Function(T item)? load;

  /// What an item is known by when the data is read again; no two in the tree have the same.
  final String Function(T item) itemId;

  /// What a screen reader is told and typing finds; the row's title, unless [row] gives another.
  final String Function(T item) name;

  final TreeRow Function(BuildContext context, T item)? row;

  /// The tree's name for a screen reader.
  final String? label;

  /// The id of the item that is chosen.
  final String? selected;

  /// An item was pressed, or Enter or Space on it. With none, a press opens and closes.
  final ValueChanged<T>? onSelect;

  /// An item was pressed twice, or Enter pressed on the one that is [selected]. The first press chooses it at once. Only
  /// together with [onSelect].
  final ValueChanged<T>? onOpen;

  /// To open, close and show items from outside; the tree has one of its own without.
  final TreeController? controller;

  /// Whether an item is open until the person or [controller] turns it.
  final bool Function(T item)? startsOpen;

  /// Words of which an item has all, or something in it has; those show with what they are in, open. An item that has them
  /// shows all that is in it. What the person had open is back when this is empty again.
  final String filter;

  /// What [filter] looks in; the [name] without.
  final String Function(T item)? searched;

  /// The menu of an item: by the right button, a held finger, and the menu key and Shift+F10 at its row. With `Steering.arrows` by
  /// a held OK too.
  final FutureOr<List<ShellMenuItem>> Function(T item)? menu;

  /// What a `DragTarget` gets of a row dragged there with a mouse or a pen; null for a row that cannot be. A finger scrolls:
  /// have an entry in the [menu] for the same.
  final Object? Function(T item)? drag;

  /// Whether a mouse drawn over the rows selects their text.
  final bool selectableText;

  final EdgeInsets padding;

  /// False for a short tree in a page that scrolls: all the rows are built and none scroll by themselves.
  final bool scrolls;

  @override
  State<ItemTree<T>> createState() => _ItemTreeState<T>();
}

/// A row that is no item: what became of an answer, or of the filter.
enum _Note { loading, failed, empty, noMatch, partly }

/// A row that shows.
class _Shown<T> {
  _Shown(this.item, this.id, {required this.parent, required this.level})
    : note = null,
      reason = null;

  /// A row that says [note] of [item], in whose place it stands.
  _Shown.note(
    _Note this.note,
    this.item, {
    required String of,
    required this.parent,
    required this.level,
    this.reason,
  }) : id = '$of\u0000';

  /// Null for a note on the whole tree.
  final T? item;
  final String id;
  final _Note? note;

  /// Why it failed.
  final Object? reason;

  /// The index of the row it is in.
  final int? parent;
  final int level;
  int place = 1, count = 1;

  /// Null where nothing is in it.
  bool? open;
}

/// What keeps a walk through the items from going on for ever.
class _Walk {
  static const _most = 500;

  /// Of a debug build alone: a set of all ids takes longer to fill than the rest of a walk.
  final _ids = <String>{};
  bool _over = false;

  /// Notes the id of an item that is reached.
  void at(String id) {
    assert(
      _ids.add(id),
      'Two items of an ItemTree have the id "$id". Each needs one of its own; an item that is in itself, as a link to what '
      'holds it, is to have no children.',
    );
  }

  bool goesInto(String id, int level) {
    if (_over) return false;
    if (level < _most) return true;
    assert(
      false,
      'An ItemTree goes on for more than $_most levels, at "$id". Do the children lead back to what they are in, as a link does?',
    );
    _over = true;
    return false;
  }
}

class _ItemTreeState<T> extends State<ItemTree<T>> {
  final _rows = GlobalKey<IdRowsState>();
  final _region = FocusNode(debugLabel: 'tree text', skipTraversal: true);

  TreeController? _own;
  late TreeController _open;

  /// The rows as last built, and those before them.
  List<_Shown<T>> _shown = const [], _before = const [];

  /// The rows whose text can be selected, for a copy of several to have a line for each.
  final _lines = <_LineText>{};

  /// What [ItemTree.load] gave, what it is asked for now and why it failed, by the ids of the items.
  final _given = <String, List<T>>{};
  final _asked = <String, Object>{};
  final _failed = <String, Object>{};

  /// Those of [_given] that are to be asked for again.
  final _stale = <String>{};

  /// The items to ask for after this frame.
  final _wanted = <String, T>{};

  /// Whether a filter is there, and what the person turned meanwhile.
  bool _filters = false;
  final _turnedMeanwhile = <String, bool>{};

  /// The item [TreeController.show] named, until it has a row.
  String? _seeking;

  /// The row pressed a moment ago: another press on it opens.
  String? _pressed;
  Timer? _pressing;

  String _typed = '';
  Timer? _typing;

  @override
  void initState() {
    super.initState();
    _open = widget.controller ?? (_own = TreeController());
    _open.addListener(_turned);
    // A press on text gives the focus to what selects it; the keys are the rows'.
    _region.addListener(() {
      final at = _region.hasPrimaryFocus ? _rows.currentState : null;
      at?.focus();
    });
  }

  @override
  void didUpdateWidget(ItemTree<T> old) {
    super.didUpdateWidget(old);
    if (widget.filter != old.filter) _turnedMeanwhile.clear();
    if (widget.controller == old.controller) return;
    _open.removeListener(_turned);
    if (widget.controller != null) {
      _own?.dispose();
      _own = null;
    }
    _open = widget.controller ?? (_own = TreeController());
    _open.addListener(_turned);
  }

  @override
  void dispose() {
    _open.removeListener(_turned);
    _own?.dispose();
    _region.dispose();
    _typing?.cancel();
    _pressing?.cancel();
    super.dispose();
  }

  void _turned() {
    for (final each in _open._again) {
      for (final id
          in each == null ? {..._given.keys, ..._failed.keys} : {each}) {
        _failed.remove(id);
        _asked.remove(id);
        _stale.add(id);
      }
    }
    _open._again.clear();
    setState(() {});
  }

  /// What is known to be in an item; null while nothing is.
  List<T>? _inside(T item, String id) => widget.children(item) ?? _given[id];

  /// The rows that show. Each item that is looked at gives its children and the text for the filter once, and its id once if
  /// it shows.
  List<_Shown<T>> _read() {
    final words = widget.filter.toLowerCase().split(RegExp(r'\s+'))
      ..removeWhere((word) => word.isEmpty);
    final filters = _filters = words.isNotEmpty;
    final searched = widget.searched ?? widget.name;
    final rows = <_Shown<T>>[];
    final asked = <String>{};
    final walk = _Walk();
    var partly = false;

    /// Adds those of [items] that the filter lets show, [all] of them in an item that matches; whether there are any.
    bool add(List<T> items, int? parent, int level, {required bool all}) {
      final beside = <_Shown<T>>[];
      for (final item in items) {
        final own = widget.children(item);
        final leaf = own != null && own.isEmpty;
        final text = all ? '' : searched(item).toLowerCase();
        final found = all || words.every(text.contains);
        if (leaf && !found) continue;
        final id = widget.itemId(item);
        walk.at(id);
        final inside = own ?? _given[id];
        final at = rows.length;
        final row = _Shown(item, id, parent: parent, level: level);
        rows.add(row);
        final goesOn = inside != null && inside.isNotEmpty;
        if (filters) {
          partly = partly || inside == null;
          final under =
              goesOn &&
              walk.goesInto(id, level) &&
              add(inside, at, level + 1, all: found);
          if (!found && !under) {
            rows.length = at;
            continue;
          }
        }
        beside.add(row);
        if (leaf) continue;
        final open = row.open = filters
            ? _turnedMeanwhile[id] ?? goesOn
            : _open._turned[id] ?? widget.startsOpen?.call(item) ?? false;
        if (!open) {
          rows.length = at + 1;
          continue;
        }
        if (own == null) {
          asked.add(id);
          if (!_asked.containsKey(id) &&
              !_failed.containsKey(id) &&
              (inside == null || _stale.contains(id))) {
            _wanted[id] = item;
          }
        }
        final note = _failed.containsKey(id)
            ? _Note.failed
            : inside == null
            ? _Note.loading
            : inside.isEmpty
            ? _Note.empty
            : null;
        if (note != null) {
          rows.add(
            _Shown.note(
              note,
              item,
              of: id,
              parent: at,
              level: level + 1,
              reason: _failed[id],
            ),
          );
        } else if (!filters && walk.goesInto(id, level)) {
          add(inside!, at, level + 1, all: true);
        }
      }
      for (final (index, row) in beside.indexed) {
        row
          ..place = index + 1
          ..count = beside.length;
      }
      return beside.isNotEmpty;
    }

    final any = add(widget.roots, null, 1, all: !filters);
    // An answer to what is closed or gone is not waited for, and what failed is asked again as it opens.
    _asked.removeWhere((id, _) => !asked.contains(id));
    _failed.removeWhere((id, _) => !asked.contains(id));
    void say(_Note note) => rows.add(
      _Shown.note(note, null, of: note.name, parent: null, level: 1),
    );
    if (filters && !any && widget.roots.isNotEmpty) say(_Note.noMatch);
    if (partly) say(_Note.partly);
    return rows;
  }

  Future<void> _ask(String id, T item) async {
    assert(widget.load != null, 'children gave null, and there is no load');
    final asked = _asked[id] = Object();
    List<T>? inside;
    Object? failed;
    try {
      inside = await widget.load!(item);
    } catch (error) {
      failed = error;
    }
    if (!mounted || _asked[id] != asked) return;
    setState(() {
      _asked.remove(id);
      _stale.remove(id);
      if (inside != null) {
        _given[id] = inside;
      } else {
        _given.remove(id);
        _failed[id] = failed!;
      }
    });
  }

  void _askAgain(String id) => setState(() => _failed.remove(id));

  /// The ids of what the item [id] is in; null where it is not in the tree.
  Set<String>? _within(String id) {
    final walk = _Walk();
    final within = <String>[];
    bool look(List<T> items) {
      for (final item in items) {
        final each = widget.itemId(item);
        if (each == id) return true;
        walk.at(each);
        if (!walk.goesInto(each, within.length + 1)) continue;
        within.add(each);
        if (look(_inside(item, each) ?? const [])) return true;
        within.removeLast();
      }
      return false;
    }

    return look(widget.roots) ? within.toSet() : null;
  }

  /// Asks for what opened, and goes to what [TreeController.show] named: after the frame, for both tell the app something.
  void _afterFrame(Duration _) {
    if (!mounted) return;
    final wanted = {..._wanted};
    _wanted.clear();
    wanted.forEach((id, item) => unawaited(_ask(id, item)));
    if (_open._shown case (final id, final given)) {
      _open._shown = null;
      final within = given.isEmpty ? _within(id) : given;
      _seeking = within == null ? null : id;
      if (within != null && _open._turn(within, true)) return;
    }
    final id = _seeking;
    if (id == null) return;
    if (_shown.any((row) => row.id == id)) {
      _seeking = null;
      _rows.currentState?.goTo(id);
    } else if (_asked.isEmpty) {
      _seeking = null;
    }
  }

  /// The row the keyboard goes to when the one of [gone] is there no more: the one that has its place beside the others, or
  /// what it was in when nothing shows there.
  String? _instead(String gone) {
    var row = _before.where((row) => row.id == gone).firstOrNull;
    while (row != null) {
      final up = row.parent == null ? null : _before[row.parent!];
      final at = up == null
          ? null
          : _shown.indexWhere((row) => row.id == up.id);
      if (at == null || at >= 0) {
        final beside = _shown.where((each) => each.parent == at).toList();
        return beside.isEmpty
            ? up?.id
            : beside[math.min(row.place, beside.length) - 1].id;
      }
      row = up;
    }
    return null;
  }

  void _turn(Iterable<String> ids, {required bool open}) {
    _seeking = null;
    if (_filters) {
      setState(() => _turnedMeanwhile.addAll({for (final id in ids) id: open}));
    } else {
      _open._turn(ids, open);
    }
  }

  void _turnRow(_Shown<T> row) {
    if (row.open case final open?) _turn([row.id], open: !open);
  }

  bool _opens(_Shown<T> row) =>
      widget.onOpen != null && widget.onSelect != null && row.note == null;

  void _press(_Shown<T> row) {
    _rows.currentState!.takeKeyboard(row.id);
    final again = _pressed == row.id;
    _pressing?.cancel();
    _pressed = null;
    if (again && _opens(row)) return widget.onOpen!(row.item as T);
    if (_opens(row)) {
      _pressed = row.id;
      _pressing = Timer(kDoubleTapTimeout, () => _pressed = null);
    }
    _choose(row);
  }

  void _choose(_Shown<T> row) {
    _seeking = null;
    if (row.note != null) {
      if (row.note == _Note.failed) _askAgain(_shown[row.parent!].id);
    } else if (widget.onSelect case final select?) {
      select(row.item as T);
    } else {
      _turnRow(row);
    }
  }

  KeyEventResult _key(KeyEvent event, int at) {
    final row = _shown[at];
    _seeking = null;
    void goTo(int index) => _rows.currentState!.goTo(_shown[index].id);
    final ltr = Directionality.of(context) == TextDirection.ltr;
    final arrows = byArrows(context);
    switch (event.logicalKey) {
      case LogicalKeyboardKey.arrowLeft || LogicalKeyboardKey.arrowRight:
        if ((event.logicalKey == LogicalKeyboardKey.arrowRight) == ltr) {
          // Down goes into an open item: with arrows alone this one is for the row's buttons.
          if (arrows && row.open != false) return KeyEventResult.ignored;
          if (row.open case final open?) open ? goTo(at + 1) : _turnRow(row);
        } else if (row.open ?? false) {
          _turnRow(row);
        } else if (row.parent case final parent?) {
          goTo(parent);
        } else if (arrows) {
          return KeyEventResult.ignored;
        }
        return KeyEventResult.handled;
      case final key when isOk(key):
        if (event is KeyDownEvent) {
          _opens(row) && widget.selected == row.id
              ? widget.onOpen!(row.item as T)
              : _choose(row);
        }
        return KeyEventResult.handled;
      case LogicalKeyboardKey.space when _typed.isEmpty:
        if (event is KeyDownEvent) _choose(row);
        return KeyEventResult.handled;
    }
    final character = event.character;
    if (character == null || character.trim().isEmpty && character != ' ') {
      return KeyEventResult.ignored;
    }
    if (character == '*') {
      _turn([
        for (final each in _shown)
          if (each.parent == row.parent && each.open == false) each.id,
      ], open: true);
    } else {
      _type(character.toLowerCase(), at);
    }
    return KeyEventResult.handled;
  }

  /// Goes to the next row whose name begins with what is typed; one letter again and again goes through those it begins.
  void _type(String character, int at) {
    _typing?.cancel();
    _typing = Timer(const Duration(seconds: 1), () => _typed = '');
    _typed += character;
    final same = _typed.split('').every((each) => each == character);
    final sought = same ? character : _typed;
    for (var step = same ? 1 : 0; step <= _shown.length; step++) {
      final row = _shown[(at + step) % _shown.length];
      if (row.note != null) continue;
      if (widget.name(row.item as T).toLowerCase().startsWith(sought)) {
        return _rows.currentState!.goTo(row.id);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    _before = _shown;
    _shown = _read();
    if (_wanted.isNotEmpty || _open._shown != null || _seeking != null) {
      WidgetsBinding.instance.addPostFrameCallback(_afterFrame);
    }
    if (_shown.isEmpty) return const SizedBox();
    final dense = compactnessOf(context) > .5;
    final rows = LayoutBuilder(
      builder: (context, box) => IdRows(
        key: _rows,
        ids: [for (final row in _shown) row.id],
        leastRow: dense ? 30 : 48,
        padding: widget.padding,
        scrolls: widget.scrolls,
        asList: true,
        label: widget.label,
        instead: _instead,
        chosen: widget.selected,
        onKey: _key,
        onStep: () => _seeking = null,
        menu: widget.menu == null
            ? null
            : (index) {
                final row = _shown[index];
                if (row.note != null) return null;
                return () => widget.menu!(row.item as T);
              },
        row: (context, index, {required focused}) => _row(
          context,
          _shown[index],
          focused: focused,
          dense: dense,
          most: box.maxWidth / 3,
        ),
      ),
    );
    if (!widget.selectableText) return rows;
    return SelectionArea(focusNode: _region, child: rows);
  }

  Widget _row(
    BuildContext context,
    _Shown<T> row, {
    required bool focused,
    required bool dense,
    required double most,
  }) {
    final selected = widget.selected == row.id;
    final ring = focused && marksFocus(context);
    final around = EdgeInsetsDirectional.only(
      // Deep items keep two thirds of the width for what they show.
      start: 4 + math.min((row.level - 1) * 16, most),
      end: dense ? 8 : 12,
    );
    return Semantics(
      role: SemanticsRole.listItem,
      container: true,
      explicitChildNodes: true,
      child: Material(
        color: selected ? ShellLook.of(context).selected : Colors.transparent,
        child: DecoratedBox(
          position: DecorationPosition.foreground,
          decoration: BoxDecoration(
            border: ring
                ? Border.all(
                    color: LookTokens.of(context).accent,
                    width: ShellReach.of(context).ring,
                  )
                : null,
          ),
          child: row.note == null
              ? _item(context, row, around, focused: focused, dense: dense)
              : _says(context, row, around, focused: focused, dense: dense),
        ),
      ),
    );
  }

  Widget _says(
    BuildContext context,
    _Shown<T> row,
    EdgeInsetsGeometry around, {
    required bool focused,
    required bool dense,
  }) {
    final look = LookTokens.of(context);
    final words = ShellWords.of(context);
    final said = switch (row.note!) {
      _Note.loading => words.menuLoading,
      _Note.empty => words.menuEmpty,
      _Note.failed => words.treeFailed(row.reason!),
      _Note.noMatch => words.treeNoMatch,
      _Note.partly => words.treePartly,
    };
    final failed = row.note == _Note.failed;
    return GestureDetector(
      onTap: () => _press(row),
      behavior: HitTestBehavior.opaque,
      excludeFromSemantics: true,
      child: Padding(
        padding: around,
        child: Row(
          children: [
            SizedBox(width: _arrowSide(dense)),
            Expanded(
              child: Semantics(
                container: true,
                excludeSemantics: true,
                liveRegion: true,
                label: said,
                focusable: true,
                focused: focused,
                child: Padding(
                  padding: EdgeInsets.symmetric(vertical: dense ? 5 : 10),
                  child: Text(
                    said,
                    style: TextStyle(color: failed ? look.danger : look.muted),
                  ),
                ),
              ),
            ),
            if (failed)
              ToolButton(
                icon: Icons.refresh,
                tooltip: words.treeAgain,
                onPressed: () => _press(row),
              ),
          ],
        ),
      ),
    );
  }

  static double _arrowSide(bool dense) => dense ? 24 : 44;

  Widget _item(
    BuildContext context,
    _Shown<T> row,
    EdgeInsetsGeometry around, {
    required bool focused,
    required bool dense,
  }) {
    final item = row.item as T;
    final name = widget.name(item);
    final given = widget.row?.call(context, item) ?? const TreeRow();
    final selected = widget.selected == row.id;
    final line = SideLine(
      leading: given.leading,
      title: given.title ?? Text(name),
      subtitle: given.subtitle,
      selected: selected,
    );
    Widget content = InkWell(
      onTap: () => _press(row),
      canRequestFocus: false,
      excludeFromSemantics: true,
      child: Padding(
        padding: around,
        child: Row(
          children: [
            _arrow(context, row, name, dense: dense),
            Expanded(
              child: Semantics(
                container: true,
                excludeSemantics: true,
                button: true,
                label: ShellWords.of(context).treeRow(
                  [name, ?given.subtitle].join(', '),
                  level: row.level,
                  place: row.place,
                  count: row.count,
                  open: row.open,
                ),
                selected: widget.onSelect == null ? null : selected,
                focusable: true,
                focused: focused,
                onTap: () => _press(row),
                customSemanticsActions: {
                  if (_opens(row))
                    CustomSemanticsAction(
                      label: ShellWords.of(context).treeOpen,
                    ): () =>
                        widget.onOpen!(item),
                  if (widget.menu != null)
                    ...menuAction(
                      context,
                      () => _rows.currentState!.openMenu(row.id),
                    ),
                },
                child: Padding(
                  padding: EdgeInsets.symmetric(vertical: dense ? 5 : 10),
                  child: widget.selectableText
                      ? _Line(all: _lines, child: line)
                      : line,
                ),
              ),
            ),
            ...given.trailing,
          ],
        ),
      ),
    );
    if (widget.menu != null) {
      content = MenuPress(
        onMenu: (at) => _rows.currentState!.openMenuAt(row.id, at),
        child: content,
      );
    }
    if (widget.drag?.call(item) case final data?) {
      content = _RowDrag(
        data: data,
        feedback: _dragged(context, given, name),
        child: content,
      );
    }
    return content;
  }

  Widget _arrow(
    BuildContext context,
    _Shown<T> row,
    String name, {
    required bool dense,
  }) {
    final size = _arrowSide(dense);
    final open = row.open;
    if (open == null) return SizedBox(width: size);
    void turn() {
      _rows.currentState!.takeKeyboard(row.id);
      _turnRow(row);
    }

    return Semantics(
      container: true,
      button: true,
      expanded: open,
      label: ShellWords.of(context).treeArrow(name, open: open),
      onTap: turn,
      child: InkResponse(
        onTap: turn,
        radius: size / 2,
        canRequestFocus: false,
        excludeFromSemantics: true,
        child: SizedBox.square(
          dimension: size,
          child: Icon(
            open
                ? Icons.expand_more
                : Directionality.of(context) == TextDirection.ltr
                ? Icons.chevron_right
                : Icons.chevron_left,
            size: dense ? 18 : 24,
            color: widget.selected == row.id
                ? ShellLook.of(context).onSelected
                : LookTokens.of(context).muted,
          ),
        ),
      ),
    );
  }

  Widget _dragged(BuildContext context, TreeRow given, String name) {
    final look = LookTokens.of(context);
    return InheritedTheme.captureAll(
      context,
      Material(
        color: look.raised,
        elevation: 4,
        borderRadius: BorderRadius.circular(look.controlRadius),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 260),
            child: SideLine(
              leading: given.leading,
              title: Text(name),
              selected: false,
            ),
          ),
        ),
      ),
    );
  }
}

/// A [Draggable] for a mouse and a pen: a finger that moves on a row scrolls.
class _RowDrag extends Draggable<Object> {
  const _RowDrag({
    required super.data,
    required super.feedback,
    required super.child,
  }) : super(dragAnchorStrategy: pointerDragAnchorStrategy);

  @override
  MultiDragGestureRecognizer createRecognizer(
    GestureMultiDragStartCallback onStart,
  ) => ImmediateMultiDragGestureRecognizer(
    supportedDevices: {PointerDeviceKind.mouse, PointerDeviceKind.stylus},
    allowedButtonsFilter: (buttons) => buttons == kPrimaryButton,
  )..onStart = onStart;
}

/// A row's text, copied on a line of its own.
class _Line extends StatefulWidget {
  const _Line({required this.all, required this.child});

  final Set<_LineText> all;
  final Widget child;

  @override
  State<_Line> createState() => _LineState();
}

class _LineState extends State<_Line> {
  late final _text = _LineText(widget.all, () {
    final box = context.findRenderObject()! as RenderBox;
    return box.localToGlobal(Offset.zero).dy;
  });

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) =>
      SelectionContainer(delegate: _text, child: widget.child);
}

class _LineText extends StaticSelectionContainerDelegate {
  _LineText(this._all, this._top) {
    _all.add(this);
  }

  final Set<_LineText> _all;
  final double Function() _top;

  SelectedContent? get _own => super.getSelectedContent();

  @override
  SelectedContent? getSelectedContent() {
    final own = _own;
    if (own == null || own.plainText.isEmpty) return own;
    final follows = _all.any(
      (each) =>
          each._top() < _top() && (each._own?.plainText.isNotEmpty ?? false),
    );
    return follows ? SelectedContent(plainText: '\n${own.plainText}') : own;
  }

  @override
  void dispose() {
    _all.remove(this);
    super.dispose();
  }
}
