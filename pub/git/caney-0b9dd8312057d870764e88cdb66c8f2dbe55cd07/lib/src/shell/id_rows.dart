import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show defaultTargetPlatform, listEquals;
import 'package:flutter/rendering.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import '../web/browser_menu.dart' show holdBrowserMenu;
import 'arrow_keys.dart';
import 'far_rows.dart';
import 'focus_mark.dart';
import 'reach.dart';
import 'tool_button.dart';

/// The rows of a table or a tree, known by their ids: one Tab stop whose place, like the scroll's, stays with a row when the
/// rows change, a menu for each, and a list that builds what is seen.
class IdRows extends StatefulWidget {
  const IdRows({
    super.key,
    required this.ids,
    required this.row,
    required this.leastRow,
    this.walks = true,
    this.onKey,
    this.onSelectAll,
    this.onStep,
    this.menu,
    this.instead,
    this.chosen,
    this.padding = EdgeInsets.zero,
    this.scrolls = true,
    this.asList = false,
    this.label,
  });

  final List<String> ids;

  /// Draws a row; [focused] when the keyboard's place is at it and has the focus.
  final Widget Function(
    BuildContext context,
    int index, {
    required bool focused,
  })
  row;

  /// The height a row is guessed to have before one was laid out.
  final double leastRow;

  /// Whether the keyboard goes through the rows.
  final bool walks;

  /// A key for the row at [index] that is none of the keys which go through the rows.
  final KeyEventResult Function(KeyEvent event, int index)? onKey;

  /// Ctrl+A (Cmd+A) while the keyboard is at a row; without it the key goes on.
  final VoidCallback? onSelectAll;

  /// A key went through the rows.
  final VoidCallback? onStep;

  /// What the menu of a row is asked with.
  final ShellMenuItems? Function(int index)? menu;

  /// The row the keyboard goes to when the one it is at, [gone], is there no more; null for the one that has its place.
  final String? Function(String gone)? instead;

  /// The row that is chosen, where the keyboard comes in first with arrows alone.
  final String? chosen;

  final EdgeInsets padding;
  final bool scrolls;

  /// Whether a screen reader is told a list of this [label]; each row says then that it is an item of one.
  final bool asList;
  final String? label;

  @override
  State<IdRows> createState() => IdRowsState();
}

class IdRowsState extends State<IdRows> {
  final _focus = FocusNode(debugLabel: 'rows');
  final _scroll = ScrollController();

  /// Where each row that is built is.
  final _built = <String, BuildContext>{};

  /// The row the keyboard is at, and the place it had, for when it is gone.
  String? _cursor;
  int _at = 0;

  /// Tells the rows that the keyboard's place or the focus changed: those two rows it changes are built, and no other.
  final _marks = _Marks();

  /// The focus comes from a press on a row, which is where the person sees it.
  bool _byPress = false;

  /// The rows' ids and each one's place, as last built, and the heights the list counts with.
  List<String> _ids = const [];
  _Places _places = _Places(const []);
  RowHeights? _heights;

  final _menu = GlobalKey<MenuAtState>();

  @override
  void initState() {
    super.initState();
    // Before a press on a row brings the focus.
    watchFocus();
    _focus.addListener(_focusChanged);
    focusMarkChanges.addListener(_marks.tell);
  }

  @override
  void dispose() {
    focusMarkChanges.removeListener(_marks.tell);
    _focus.dispose();
    _scroll.dispose();
    _marks.dispose();
    super.dispose();
  }

  void _focusChanged() {
    final pressed = _byPress;
    _byPress = false;
    final came = _focus.hasPrimaryFocus && !pressed && _ids.isNotEmpty;
    if (came) {
      _cursor ??= _chosen ?? _firstInView() ?? _ids.first;
      _cursorIndex();
    }
    _marks.tell();
    if (came) _bringIn();
  }

  String? get _chosen => byArrows(context) && _places[widget.chosen] != null
      ? widget.chosen
      : null;

  /// Whether [node] is that of rows one of which is chosen.
  static bool isAtChosen(FocusNode node) {
    final rows = node.context?.findAncestorStateOfType<IdRowsState>();
    return rows?._focus == node && rows?._chosen != null;
  }

  /// The first row that is whole in view, or with none the one that covers it; null where none is laid out.
  String? _firstInView() {
    if (!_scroll.hasClients) return null;
    final top = _scroll.position.pixels - 0.5;
    ({String id, double at})? whole, part;
    for (final id in _built.keys) {
      final box = _boxOf(id);
      if (box == null) continue;
      final at = RenderAbstractViewport.of(box)
          .getOffsetToReveal(box, 0)
          .offset;
      if (at >= top) {
        if (whole == null || at < whole.at) whole = (id: id, at: at);
      } else if (part == null || at > part.at) {
        part = (id: id, at: at);
      }
    }
    final bottom = top + _scroll.position.viewportDimension;
    if (whole != null && (whole.at < bottom || part == null)) return whole.id;
    return part?.id;
  }

  /// The place of the row the keyboard is at; when that row is gone, of the one it goes to.
  int _cursorIndex() {
    final id = _cursor;
    if (id == null || _ids.isEmpty) return -1;
    final index =
        _places[id] ??
        _places[widget.instead?.call(id)] ??
        math.min(_at, _ids.length - 1);
    _cursor = _ids[index];
    return _at = index;
  }

  /// OK as it went down on a row that has a menu, until it is known whether it is held.
  KeyEvent? _pressed;

  /// With arrows alone a held OK opens the row's menu, so a short one is for the row as it comes up. Null for another key.
  KeyEventResult? _okHeld(FocusNode node, KeyEvent event) {
    if (!isOk(event.logicalKey) ||
        !node.hasPrimaryFocus ||
        widget.menu == null ||
        !byArrows(context)) {
      return null;
    }
    final at = _cursorIndex();
    if (at < 0) return null;
    final pressed = _pressed;
    switch (event) {
      case KeyDownEvent():
        _pressed = event;
      case KeyRepeatEvent():
        _pressed = null;
        if (pressed != null) {
          ArrowKeys.of(context)?.spend(event);
          openMenu(_ids[at]);
        }
      default:
        _pressed = null;
        if (pressed != null) widget.onKey?.call(pressed, at);
    }
    return KeyEventResult.handled;
  }

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (_okHeld(node, event) case final result?) return result;
    if (asksForMenu(event) && widget.menu != null) {
      final at = _cursorIndex();
      if (at < 0) return KeyEventResult.ignored;
      if (event is KeyDownEvent) {
        if (node.hasPrimaryFocus) {
          openMenu(_ids[at]);
        } else if (widget.menu!(at) case final items?) {
          _menu.currentState!.openUnder(
            items,
            FocusManager.instance.primaryFocus?.rect,
          );
        }
      }
      return KeyEventResult.handled;
    }
    if (event is KeyUpEvent || _ids.isEmpty) return KeyEventResult.ignored;
    final keys = HardwareKeyboard.instance;
    final all = widget.onSelectAll;
    if (all != null &&
        node.hasPrimaryFocus &&
        event.logicalKey == LogicalKeyboardKey.keyA &&
        (defaultTargetPlatform == TargetPlatform.macOS ||
                defaultTargetPlatform == TargetPlatform.iOS
            ? keys.isMetaPressed
            : keys.isControlPressed) &&
        !keys.isAltPressed &&
        !keys.isShiftPressed) {
      all();
      return KeyEventResult.handled;
    }
    if (keys.isControlPressed || keys.isMetaPressed || keys.isAltPressed) {
      return KeyEventResult.ignored;
    }
    final arrows = widget.walks && byArrows(context);
    if (!node.hasPrimaryFocus) {
      // Any other key for a button or a field in a row is that one's.
      return arrows ? _keyInside(event) : KeyEventResult.ignored;
    }
    final last = _ids.length - 1;
    final now = _cursorIndex();
    final to = switch (event.logicalKey) {
      LogicalKeyboardKey.arrowDown => now + 1,
      LogicalKeyboardKey.arrowUp => now - 1,
      LogicalKeyboardKey.pageDown => now + _page,
      LogicalKeyboardKey.pageUp => now - _page,
      LogicalKeyboardKey.home => 0,
      LogicalKeyboardKey.end => last,
      _ => null,
    };
    if (to != null) {
      if (arrows && to != to.clamp(0, last) && _isArrow(event)) {
        return _leave(event);
      }
      widget.onStep?.call();
      goTo(_ids[to.clamp(0, last)]);
      return KeyEventResult.handled;
    }
    if (now < 0) return KeyEventResult.ignored;
    final done = widget.onKey?.call(event, now) ?? KeyEventResult.ignored;
    if (!arrows || done != KeyEventResult.ignored) return done;
    return switch (_along(event)) {
      1 => switch (_controls()) {
        final controls? => _toControl(event, controls.firstOrNull),
        null => KeyEventResult.handled,
      },
      -1 => _leave(event),
      _ => done,
    };
  }

  /// What the rows have no use for comes up unhandled, for what is around them; a held arrow stops at the edge.
  KeyEventResult _leave(KeyEvent event) =>
      event is KeyRepeatEvent ? KeyEventResult.handled : KeyEventResult.ignored;

  static bool _isArrow(KeyEvent event) =>
      event.logicalKey == LogicalKeyboardKey.arrowDown ||
      event.logicalKey == LogicalKeyboardKey.arrowUp;

  /// 1 for the arrow to a row's end, -1 for the one to its start, 0 for another key.
  int _along(KeyEvent event) {
    final ltr = Directionality.of(context) == TextDirection.ltr;
    return switch (event.logicalKey) {
      LogicalKeyboardKey.arrowRight => ltr ? 1 : -1,
      LogicalKeyboardKey.arrowLeft => ltr ? -1 : 1,
      _ => 0,
    };
  }

  /// The controls in the keyboard's row, in the order they are read: line by line, and along each. One is in a line that is
  /// beside the line's first. Null for a row that is not built yet.
  List<FocusNode>? _controls() {
    final row = _built[_cursor];
    if (row == null) return null;
    final ltr = Directionality.of(context) == TextDirection.ltr;
    final found = [
      for (final node in _focus.traversalDescendants)
        if (node.context?.findAncestorStateOfType<_IdRowState>()?.context ==
            row)
          (node, node.rect),
    ]..sort((a, b) => a.$2.top.compareTo(b.$2.top));
    final lines = <List<(FocusNode, Rect)>>[];
    for (final control in found) {
      if (lines.isNotEmpty && control.$2.top < lines.last.first.$2.bottom) {
        lines.last.add(control);
      } else {
        lines.add([control]);
      }
    }
    return [
      for (final line in lines)
        for (final (node, _)
            in line..sort((a, b) {
              final along = a.$2.center.dx.compareTo(b.$2.center.dx);
              return ltr ? along : -along;
            }))
          node,
    ];
  }

  KeyEventResult _toControl(KeyEvent event, FocusNode? control) {
    if (control == null) return _leave(event);
    ArrowKeys.of(context)!.rest(control);
    control.context?.findRenderObject()?.showOnScreen();
    return KeyEventResult.handled;
  }

  /// An arrow while a control in a row has the focus: along the controls and back to the row, or on to the next row, unless
  /// the control is a field that is typed into.
  KeyEventResult _keyInside(KeyEvent event) {
    final focused = FocusManager.instance.primaryFocus;
    if (ArrowKeys.of(context)!.keeps(event)) return KeyEventResult.ignored;
    final controls = _controls() ?? const [];
    final at = controls.indexWhere((node) => node == focused);
    // What a control opened, or rows within a row: not this one's.
    if (at < 0) return KeyEventResult.ignored;
    switch (_along(event)) {
      case 1:
        return _toControl(
          event,
          at + 1 < controls.length ? controls[at + 1] : null,
        );
      case -1 when at > 0:
        return _toControl(event, controls[at - 1]);
      case -1:
        _focus.requestFocus();
        return KeyEventResult.handled;
    }
    if (!_isArrow(event)) return KeyEventResult.ignored;
    final to =
        _cursorIndex() +
        (event.logicalKey == LogicalKeyboardKey.arrowDown ? 1 : -1);
    if (to < 0 || to >= _ids.length) return _leave(event);
    widget.onStep?.call();
    _focus.requestFocus();
    goTo(_ids[to]);
    return KeyEventResult.handled;
  }

  /// When the row whose control has the focus is gone, the rows have the focus, at what has its place.
  void _followGone(List<String> idsWere) {
    if (!_focus.hasFocus || _focus.hasPrimaryFocus) return;
    final row = FocusManager.instance.primaryFocus?.context
        ?.findAncestorStateOfType<_IdRowState>()
        ?.context;
    for (final MapEntry(key: id, value: built) in _built.entries) {
      if (built != row || _places[id] != null) continue;
      _cursor = id;
      _at = math.max(0, idsWere.indexOf(id));
      SchedulerBinding.instance.addPostFrameCallback((_) {
        scheduleMicrotask(() {
          final now = FocusManager.instance.primaryFocus;
          // Lost, and not given to something else.
          if (mounted &&
              now is FocusScopeNode &&
              _focus.ancestors.contains(now)) {
            _focus.requestFocus();
          }
        });
      });
      return;
    }
  }

  /// The row [id] where it is laid out in the list. One kept alive after it scrolled away is built, and is
  /// nowhere: it has no place to scroll to.
  RenderBox? _boxOf(String id) {
    final context = _built[id];
    if (context == null || !context.mounted) return null;
    final box = context.findRenderObject();
    if (box is! RenderBox || !box.attached || !box.hasSize) return null;
    for (RenderObject? at = box; at != null; at = at.parent) {
      if (at.parentData case final SliverMultiBoxAdaptorParentData place) {
        return place.keptAlive ? null : box;
      }
    }
    return box;
  }

  /// The rows a page holds, by the height of those built.
  int get _page {
    if (!_scroll.hasClients) return 10;
    final heights = [for (final id in _built.keys) ?_boxOf(id)?.size.height];
    if (heights.isEmpty) return 1;
    final each = heights.reduce((a, b) => a + b) / heights.length;
    return math.max(1, (_scroll.position.viewportDimension / each).floor() - 1);
  }

  /// Puts the keyboard's place at the row [id] and shows it.
  void goTo(String id) {
    moveTo(id);
    _bringIn();
  }

  /// Puts the keyboard's place at the row [id], where it is.
  void moveTo(String id) {
    _cursor = id;
    _at = _places[id] ?? _at;
    _marks.tell();
  }

  void focus() => _focus.requestFocus();

  /// [moveTo], with the focus.
  void takeKeyboard(String id) {
    if (id != _cursor) focusPressed();
    moveTo(id);
    _byPress = !_focus.hasPrimaryFocus;
    _focus.requestFocus();
  }

  /// Scrolls as little as shows the keyboard's row whole.
  void _bringIn() {
    final id = _cursor;
    if (id == null) return;
    if (_boxOf(id) case final box?) {
      box.showOnScreen();
      return;
    }
    if (!_scroll.hasClients) return;
    final up = _built.keys.any(
      (each) => _boxOf(each) != null && (_places[each] ?? -1) > _at,
    );
    _bringNear(id, up: up, tries: 50);
  }

  /// Goes to where the row [id] should be and shows it when it is built, or tries again: what was built on the way has made
  /// that place surer.
  void _bringNear(String id, {required bool up, required int tries}) {
    final position = _scroll.position;
    final top = widget.padding.top + _heights!.topOf(_at);
    final to = up
        ? top
        : top +
              _heights![_at] +
              widget.padding.bottom -
              position.viewportDimension;
    _scroll.jumpTo(
      _at == 0 ? 0 : to.clamp(0, math.max(0, position.maxScrollExtent)),
    );
    SchedulerBinding.instance
      ..addPostFrameCallback((_) {
        if (!mounted || _cursor != id || !_scroll.hasClients) return;
        if (_boxOf(id) case final box?) return box.showOnScreen();
        if (tries > 0) _bringNear(id, up: up, tries: tries - 1);
      })
      ..scheduleFrame();
  }

  ShellMenuItems? _itemsOf(String id) {
    final index = _places[id];
    return index == null ? null : widget.menu?.call(index);
  }

  /// Opens the menu of the row [id] under it, once it is in view.
  void openMenu(String id) {
    goTo(id);
    holdBrowserMenu(context);
    SchedulerBinding.instance
      ..addPostFrameCallback((_) {
        if (!mounted) return;
        if ((_boxOf(id), _itemsOf(id)) case (final box?, final items?)) {
          _menu.currentState?.openUnder(
            items,
            box.localToGlobal(Offset.zero) & box.size,
          );
        }
      })
      ..scheduleFrame();
  }

  /// Opens the menu of the row [id] where it was pressed.
  void openMenuAt(String id, Offset global) {
    takeKeyboard(id);
    FocusManager.instance.applyFocusChangesIfNeeded();
    if (_itemsOf(id) case final items?) {
      _menu.currentState!.openAt(items, global);
    }
  }

  /// Notes other rows, or another order. Rows in view stay where they are when others came or went above them. Where most of
  /// them no longer follow each other, as after a sort, the place in the list is what stays.
  void _noteRows() {
    final ids = widget.ids;
    if (_heights != null && listEquals(ids, _ids)) return;
    assert({...ids}.length == ids.length, 'two rows have one id');
    final (idsWere, heightsWere) = (_ids, _heights);
    _ids = ids;
    _places = _Places(ids);
    _followGone(idsWere);
    if (heightsWere == null) {
      _heights = RowHeights(ids.length, widget.leastRow);
      return;
    }
    // Only rows that were laid out are looked for: a map of all would take longer to make than the rest of an opened folder.
    final measured = {for (final at in heightsWere.measured) idsWere[at]};
    for (final (index, id) in ids.indexed) {
      if (measured.remove(id)) _places.note(id, index);
    }
    for (final gone in measured) {
      _places.note(gone, -1);
    }
    final heights = _heights = RowHeights.moved(
      heightsWere,
      ids.length,
      (was) => _places[idsWere[was]],
    );
    if (!_scroll.hasClients || !_scroll.position.hasPixels) return;
    final position = _scroll.position;
    final offset = position.pixels - widget.padding.top;
    if (offset <= 0 || idsWere.isEmpty) return;
    final first = heightsWere.rowAt(offset);
    final last = math.min(
      idsWere.length - 1,
      math.max(
        first + 1,
        heightsWere.rowAt(offset + position.viewportDimension),
      ),
    );
    // The rows in view that the next one still follows.
    final kept = [
      for (var at = first; at < last; at++)
        if (_places[idsWere[at]] case final now?
            when _places[idsWere[at + 1]] == now + 1)
          (at, now),
    ];
    if (kept.isEmpty || kept.length * 2 < last - first) return;
    final (at, now) = kept.first;
    final moved = heights.topOf(now) - heightsWere.topOf(at);
    if (moved != 0) position.correctBy(moved);
  }

  @override
  Widget build(BuildContext context) {
    _built.removeWhere((_, each) => !each.mounted);
    _noteRows();
    _cursorIndex();
    final Widget rows = ControlFocus(
      focusNode: _focus,
      canRequestFocus: widget.walks,
      skipTraversal: !widget.walks,
      // The row the keyboard is at says it has the focus.
      includeSemantics: false,
      onKeyEvent: _key,
      child: widget.scrolls ? _list() : _column(),
    );
    // One place for the menus of all rows, which opens without building them.
    return widget.menu == null
        ? rows
        : MenuAt(key: _menu, builder: (_, _, _) => rows);
  }

  Widget _column() {
    final rows = Padding(
      padding: widget.padding,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [for (var i = 0; i < _ids.length; i++) _keyed(i)],
      ),
    );
    if (!widget.asList) return rows;
    return Semantics(
      role: SemanticsRole.list,
      container: true,
      explicitChildNodes: true,
      label: widget.label,
      child: rows,
    );
  }

  Widget _list() {
    final places = _places;
    Widget rows = SliverFarRows(
      heights: _heights!,
      delegate: SliverChildBuilderDelegate(
        childCount: _ids.length,
        // An index is a node of its own around the item.
        addSemanticIndexes: !widget.asList,
        findChildIndexCallback: (key) =>
            places[(key as ValueKey<String>).value],
        (_, index) => _keyed(index),
      ),
    );
    // Inside the scroll view: an item's parent has to be the list itself.
    if (widget.asList) {
      rows = SliverSemantics(
        role: SemanticsRole.list,
        container: true,
        explicitChildNodes: true,
        label: widget.label,
        sliver: rows,
      );
    }
    return CustomScrollView(
      controller: _scroll,
      primary: false,
      slivers: [SliverPadding(padding: widget.padding, sliver: rows)],
    );
  }

  Widget _keyed(int index) {
    final id = _ids[index];
    _places.note(id, index);
    return _IdRow(
      key: ValueKey(id),
      marks: _marks,
      mark: () => _cursor != id
          ? _Mark.none
          : !_focus.hasPrimaryFocus
          ? _Mark.at
          : focusMarked
          ? _Mark.marked
          : _Mark.focused,
      gone: (context) {
        if (identical(_built[id], context)) _built.remove(id);
      },
      builder: (context, mark) {
        _built[id] = context;
        // Tab goes from the rows to the controls of the one the keyboard is at, and then out.
        return Focus(
          canRequestFocus: false,
          skipTraversal: true,
          includeSemantics: false,
          descendantsAreTraversable: !widget.walks || mark != _Mark.none,
          onFocusChange: (has) {
            if (has && widget.walks && _cursor != id) moveTo(id);
          },
          child: widget.row(
            context,
            index,
            focused: mark == _Mark.focused || mark == _Mark.marked,
          ),
        );
      },
    );
  }
}

/// Where the rows of [_ids] are.
class _Places {
  _Places(this._ids);

  final List<String> _ids;

  /// Those that were asked for; -1 for one that is not there.
  final _known = <String, int>{};

  void note(String id, int index) => _known[id] = index;

  int? operator [](String? id) {
    if (id == null) return null;
    final index = _known[id] ??= _ids.indexOf(id);
    return index < 0 ? null : index;
  }
}

/// Whether the keyboard's place is at a row, has the focus, and is [focusMarked] there.
enum _Mark { none, at, focused, marked }

class _Marks extends ChangeNotifier {
  void tell() => notifyListeners();
}

/// A row, built with its list and when its own [mark] changes.
class _IdRow extends StatefulWidget {
  const _IdRow({
    super.key,
    required this.marks,
    required this.mark,
    required this.gone,
    required this.builder,
  });

  final Listenable marks;
  final _Mark Function() mark;
  final void Function(BuildContext context) gone;
  final Widget Function(BuildContext context, _Mark mark) builder;

  @override
  State<_IdRow> createState() => _IdRowState();
}

class _IdRowState extends State<_IdRow> {
  var _mark = _Mark.none;

  @override
  void initState() {
    super.initState();
    widget.marks.addListener(_marked);
  }

  @override
  void dispose() {
    widget.marks.removeListener(_marked);
    widget.gone(context);
    super.dispose();
  }

  void _marked() {
    if (widget.mark() != _mark) setState(() {});
  }

  @override
  Widget build(BuildContext context) =>
      widget.builder(context, _mark = widget.mark());
}
