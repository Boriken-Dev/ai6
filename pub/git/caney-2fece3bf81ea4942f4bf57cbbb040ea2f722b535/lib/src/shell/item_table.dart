import 'dart:math' as math;

import 'package:flutter/rendering.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'line_end.dart';
import 'shell_look.dart';
import 'shell_words.dart';
import 'tool_button.dart' show compactnessOf;

/// The column an [ItemTable] says its rows are sorted by.
typedef ItemSort = ({String column, bool ascending});

/// One column of an [ItemTable].
class ItemColumn<T> {
  const ItemColumn({
    required this.id,
    required this.label,
    required this.cell,
    this.width,
    this.flex = 1,
    this.minWidth = 80,
    this.sortable = false,
    this.atEnd = false,
    this.actions = false,
    this.leaves,
  }) : assert(flex > 0, 'a column has a share of the room');

  final String id;

  /// The header, on two lines at most, and what a screen reader says before each cell.
  final String label;

  /// A row's cell, built each time the row is; null for one with nothing in it.
  final Widget? Function(BuildContext context, T row) cell;

  /// A fixed width; null shares what the others leave, by [flex], and has at least [minWidth].
  final double? width;
  final int flex;
  final double minWidth;

  /// Whether its header is a button that asks for a sort by it.
  final bool sortable;

  /// Whether header and cells lie at the end of the column, as numbers do.
  final bool atEnd;

  /// Whether it holds what can be done to a row: a card has these together at the end of its first line, or under the rest
  /// where there is no room for them there, with no label.
  final bool actions;

  /// When there is no room for all, columns are left out from the lowest number up; null always stays.
  final int? leaves;

  double get _least => width ?? minWidth;
}

/// Rows of the app's own data under columns, or a card a row where the table is narrow.
///
/// The app sorts, narrows and searches, and holds what is selected; the table draws [rows] as they are given,
/// builds what is in view, and keeps no row it built. The keyboard's place is a row's id, so it goes with
/// its row when the order changes.
class ItemTable<T> extends StatefulWidget {
  const ItemTable({
    super.key,
    required this.rows,
    required this.rowId,
    required this.columns,
    this.rowName,
    this.sort,
    this.onSort,
    this.onOpen,
    this.onOpenAside,
    this.selected,
    this.onSelected,
    this.below,
    this.card,
    this.empty,
    this.cardsBelow = 600,
    this.minRowHeight,
    this.padding = const EdgeInsets.symmetric(horizontal: 12),
    this.scrolls = true,
  }) : assert((selected == null) == (onSelected == null));

  final List<T> rows;

  /// What a row is known by when the rows change; no two rows have the same.
  final String Function(T row) rowId;
  final List<ItemColumn<T>> columns;

  /// A row's name for a screen reader, for the row and its checkbox.
  final String Function(T row)? rowName;

  /// The sort the rows have, shown in the header.
  final ItemSort? sort;

  /// Told the id of a sortable column whose header was pressed; which way it sorts then is the app's.
  final ValueChanged<String>? onSort;

  /// A row was pressed, or Enter on it. With none a press selects, where rows can be selected.
  final ValueChanged<T>? onOpen;

  /// A row was pressed with the middle button, or with Ctrl (Cmd on a Mac): to open it in another tab,
  /// which a browser allows inside this call.
  final ValueChanged<T>? onOpenAside;

  /// The ids selected; with [onSelected], rows have a checkbox.
  final Set<String>? selected;
  final ValueChanged<Set<String>>? onSelected;

  /// What is unfolded under a row, or null.
  final Widget? Function(BuildContext context, T row)? below;

  /// A card's content in place of the labelled cells; the action cells are beside it where it leaves them the width.
  final Widget Function(BuildContext context, T row)? card;

  /// Shown under the header when there are no rows.
  final Widget? empty;

  /// The width of the table's own room below which rows are cards; 0 keeps columns always.
  final double cardsBelow;

  /// The least height of a row; a taller cell makes its row taller. Null: 32 for a pointer and 44 for a finger, by `LookTokens.density`.
  final double? minRowHeight;

  /// Around the rows; at the sides it is inside a row in columns, and inside the header.
  final EdgeInsets padding;

  /// False for a short table in a page that scrolls: all the rows are built and none scroll by themselves.
  final bool scrolls;

  @override
  State<ItemTable<T>> createState() => _ItemTableState<T>();
}

class _ItemTableState<T> extends State<ItemTable<T>> {
  static const double _gap = 12, _box = 48;

  final _focus = FocusNode(debugLabel: 'table rows');
  final _scroll = ScrollController();

  /// Where each row that is built is.
  final _built = <String, BuildContext>{};

  /// The row the keyboard is at, and the place it had, for when it is gone.
  String? _cursor;
  int _at = 0;

  /// Tells the rows that the keyboard's place or the focus changed: those two rows it changes are built, and no other.
  final _marks = _Marks();

  /// The row the scroll offset is counted from: 0 until a row far away was gone to. A list reaches an offset only by
  /// building every row before it, so going far moves this instead.
  int _origin = 0;
  final _originKey = GlobalKey();

  /// The focus comes from a press on a row, which is where the person sees it.
  bool _byPress = false;

  /// Each row's place, as last built.
  Map<String, int> _places = const {};

  bool get _selects => widget.selected != null;
  bool get _acts => widget.onOpen != null || _selects;

  @override
  void initState() {
    super.initState();
    _focus.addListener(_focusChanged);
  }

  @override
  void dispose() {
    _focus.dispose();
    _scroll.dispose();
    _marks.dispose();
    super.dispose();
  }

  void _focusChanged() {
    final pressed = _byPress;
    _byPress = false;
    final came = _focus.hasPrimaryFocus && !pressed && widget.rows.isNotEmpty;
    if (came) {
      _cursor ??= _firstInView() ?? widget.rowId(widget.rows.first);
      _cursorIndex();
    }
    _marks.tell();
    if (came) _bringIn();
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

  /// The place of the row the keyboard is at; when that row is gone, of the one that has its place now.
  int _cursorIndex() {
    final rows = widget.rows;
    if (_cursor == null || rows.isEmpty) return -1;
    var index = rows.indexWhere((row) => widget.rowId(row) == _cursor);
    if (index < 0) {
      index = math.min(_at, rows.length - 1);
      _cursor = widget.rowId(rows[index]);
    }
    return _at = index;
  }

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    // A key for a button or a field in a cell is that one's.
    if (event is KeyUpEvent || !node.hasPrimaryFocus || widget.rows.isEmpty) {
      return KeyEventResult.ignored;
    }
    final keys = HardwareKeyboard.instance;
    if (keys.isControlPressed || keys.isMetaPressed || keys.isAltPressed) {
      return KeyEventResult.ignored;
    }
    final last = widget.rows.length - 1;
    final now = _cursorIndex();
    final to = switch (event.logicalKey) {
      LogicalKeyboardKey.arrowDown || LogicalKeyboardKey.keyJ => now + 1,
      LogicalKeyboardKey.arrowUp || LogicalKeyboardKey.keyK => now - 1,
      LogicalKeyboardKey.pageDown => now + _page,
      LogicalKeyboardKey.pageUp => now - _page,
      LogicalKeyboardKey.home => 0,
      LogicalKeyboardKey.end => last,
      _ => null,
    };
    if (to != null) {
      _goTo(to.clamp(0, last));
      return KeyEventResult.handled;
    }
    if (now < 0 || event is KeyRepeatEvent) return KeyEventResult.ignored;
    final row = widget.rows[now];
    if (event.logicalKey == LogicalKeyboardKey.space && _selects) {
      _toggle(widget.rowId(row));
      return KeyEventResult.handled;
    }
    if ((event.logicalKey == LogicalKeyboardKey.enter ||
            event.logicalKey == LogicalKeyboardKey.numpadEnter) &&
        widget.onOpen != null) {
      widget.onOpen!(row);
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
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

  void _goTo(int index) {
    _at = index;
    _moveTo(widget.rowId(widget.rows[index]));
    _bringIn();
  }

  void _moveTo(String id) {
    _cursor = id;
    _at = _places[id] ?? _at;
    _marks.tell();
  }

  /// Scrolls as little as shows the keyboard's row whole. For one that is not in the list, the list is built from
  /// there first.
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
    setState(() => _origin = up ? _at : math.max(0, _at - _fills(_mostHeight)));
    _scroll.jumpTo(0);
    _whenBuilt(id, 50);
  }

  /// Shows the row [id], further down by the view's height each frame while tall rows before it keep it from
  /// being built.
  void _whenBuilt(String id, int tries) {
    SchedulerBinding.instance.addPostFrameCallback((_) {
      if (!mounted || _cursor != id || !_scroll.hasClients) return;
      if (_boxOf(id) case final box?) return box.showOnScreen();
      if (tries == 0) return;
      final position = _scroll.position;
      _scroll.jumpTo(position.pixels + position.viewportDimension);
      _whenBuilt(id, tries - 1);
    });
    SchedulerBinding.instance.scheduleFrame();
  }

  /// The most the list can be high while the window grows: a place found for the last rows has to hold then too, as
  /// moving it is a jump.
  double get _mostHeight {
    final display = View.of(context).display;
    return math.max(
      _scroll.position.viewportDimension,
      display.size.height / display.devicePixelRatio,
    );
  }

  /// As many rows as surely fill [height]: with fewer after [_origin] there would be room below the last.
  int _fills(double height) => (height / math.max(24, _leastRow)).ceil();

  void _toggle(String id) {
    final now = {...widget.selected!};
    if (!now.remove(id)) now.add(id);
    widget.onSelected!(now);
  }

  void _toggleAll(bool all) {
    final shown = widget.rows.map(widget.rowId);
    widget.onSelected!(
      all
          ? widget.selected!.difference(shown.toSet())
          : widget.selected!.union(shown.toSet()),
    );
  }

  void _aside(T row) {
    _moveTo(widget.rowId(row));
    widget.onOpenAside!(row);
  }

  void _pressed(T row) {
    final keys = HardwareKeyboard.instance;
    if (widget.onOpenAside != null &&
        (keys.isControlPressed || keys.isMetaPressed)) {
      return _aside(row);
    }
    if (!_acts) return;
    final id = widget.rowId(row);
    _moveTo(id);
    _byPress = !_focus.hasPrimaryFocus;
    _focus.requestFocus();
    final open = widget.onOpen;
    if (open != null) {
      open(row);
    } else {
      _toggle(id);
    }
  }

  /// The columns there is room for in [room], each with its width.
  List<(ItemColumn<T>, double)> _fit(double room) {
    final shown = [...widget.columns];
    double needed() => shown.fold(
      _gap * math.max(0, shown.length - 1),
      (sum, each) => sum + each._least,
    );
    while (needed() > room) {
      final next = shown
          .where((each) => each.leaves != null)
          .fold<ItemColumn<T>?>(
            null,
            (a, b) => a == null || b.leaves! < a.leaves! ? b : a,
          );
      if (next == null) break;
      shown.remove(next);
    }
    if (shown.isEmpty) return const [];
    final free = math.max(0.0, room - _gap * (shown.length - 1));
    final least = shown.fold(0.0, (sum, each) => sum + each._least);
    // With no more to leave out, all give way alike.
    if (least > free) {
      return [for (final each in shown) (each, each._least * free / least)];
    }
    // A column whose share is less than its least has that, and the others share the rest.
    final widths = {for (final each in shown) each: ?each.width};
    var open = shown.where((each) => each.width == null).toList();
    while (open.isNotEmpty) {
      final left = free - widths.values.fold(0.0, (a, b) => a + b);
      final flex = open.fold(0, (sum, each) => sum + each.flex);
      final small = [
        for (final each in open)
          if (left * each.flex / flex < each.minWidth) each,
      ];
      if (small.isEmpty) {
        for (final each in open) {
          widths[each] = left * each.flex / flex;
        }
        break;
      }
      for (final each in small) {
        widths[each] = each.minWidth;
      }
      open = [
        for (final each in open)
          if (!small.contains(each)) each,
      ];
    }
    return [for (final each in shown) (each, widths[each]!)];
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      _built.removeWhere((_, each) => !each.mounted);
      _cursorIndex();
      final cards = box.maxWidth < widget.cardsBelow;
      final columns = cards
          ? <(ItemColumn<T>, double)>[]
          : _fit(
              math.max(
                0,
                box.maxWidth -
                    widget.padding.horizontal -
                    (_selects ? _box : 0),
              ),
            );
      final places = _places = {
        for (final (index, row) in widget.rows.indexed)
          widget.rowId(row): index,
      };
      assert(places.length == widget.rows.length, 'two rows have one id');
      if (widget.scrolls) {
        _origin = math.min(
          _origin,
          math.max(0, widget.rows.length - _fills(box.maxHeight)),
        );
      }
      final Widget rows = widget.rows.isEmpty
          ? widget.empty ?? const SizedBox()
          : Focus(
              focusNode: _focus,
              canRequestFocus: _acts,
              skipTraversal: !_acts,
              // The row the keyboard is at says it has the focus.
              includeSemantics: false,
              onKeyEvent: _key,
              child: widget.scrolls
                  ? _list(columns, cards)
                  : Padding(
                      padding: _around(cards),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          for (var i = 0; i < widget.rows.length; i++)
                            _keyed(i, columns, cards),
                        ],
                      ),
                    ),
            );
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: widget.scrolls ? MainAxisSize.max : MainAxisSize.min,
        children: [
          if (!cards)
            _header(context, columns)
          else if (_selects && widget.rows.isNotEmpty)
            _allRow(context),
          if (widget.scrolls) Expanded(child: rows) else rows,
        ],
      );
    },
  );

  Widget _keyed(int index, List<(ItemColumn<T>, double)> columns, bool cards) {
    final row = widget.rows[index];
    final id = widget.rowId(row);
    return _TableRow(
      key: ValueKey(id),
      marks: _marks,
      mark: () => _cursor != id
          ? _Mark.none
          : _focus.hasPrimaryFocus
          ? _Mark.focused
          : _Mark.at,
      gone: (context) {
        if (identical(_built[id], context)) _built.remove(id);
      },
      builder: (context, mark) {
        _built[id] = context;
        // Tab goes from the rows to the controls of the one the keyboard is at, and then out of the table.
        return Focus(
          canRequestFocus: false,
          skipTraversal: true,
          includeSemantics: false,
          descendantsAreTraversable: !_acts || mark != _Mark.none,
          onFocusChange: (has) {
            if (has && _acts && _cursor != id) _moveTo(id);
          },
          child: _item(row, id, columns, cards, mark == _Mark.focused),
        );
      },
    );
  }

  /// The rows from [_origin] down, and those before it upward from there.
  Widget _list(List<(ItemColumn<T>, double)> columns, bool cards) {
    final origin = _origin, places = _places;
    Widget part({required bool before}) => SliverList.builder(
      itemCount: before ? origin : widget.rows.length - origin,
      findChildIndexCallback: (key) {
        final place = places[(key as ValueKey<String>).value];
        if (place == null || (place < origin) != before) return null;
        return before ? origin - 1 - place : place - origin;
      },
      itemBuilder: (_, index) =>
          _keyed(before ? origin - 1 - index : origin + index, columns, cards),
    );
    final around = _around(cards);
    return CustomScrollView(
      controller: _scroll,
      primary: false,
      center: _originKey,
      slivers: [
        if (origin > 0)
          SliverPadding(
            padding: around.copyWith(bottom: 0),
            sliver: part(before: true),
          ),
        SliverPadding(
          key: _originKey,
          padding: origin > 0 ? around.copyWith(top: 0) : around,
          sliver: part(before: false),
        ),
      ],
    );
  }

  double get _leastRow =>
      widget.minRowHeight ?? 44 - 12 * compactnessOf(context);

  /// The table's padding at its sides, which a row in columns has inside, so that its ground and its line reach the edges.
  EdgeInsets get _sides => widget.padding.copyWith(top: 0, bottom: 0);

  /// What of the table's padding is around the rows.
  EdgeInsets _around(bool cards) =>
      cards ? widget.padding : widget.padding.copyWith(left: 0, right: 0);

  /// The side of a checkbox: a box of 18 and what a pointer or a finger needs around it.
  double get _checkSide => compactnessOf(context) > .5 ? 32 : 48;

  Widget _checkbox({
    required bool? value,
    required String semanticLabel,
    required ValueChanged<bool?>? onChanged,
    bool tristate = false,
  }) => Checkbox(
    tristate: tristate,
    value: value,
    semanticLabel: semanticLabel,
    onChanged: onChanged,
    visualDensity: _checkSide < 48
        ? VisualDensity.compact
        : VisualDensity.standard,
    materialTapTargetSize: _checkSide < 48
        ? MaterialTapTargetSize.shrinkWrap
        : MaterialTapTargetSize.padded,
  );

  Widget _checkAll(BuildContext context) {
    final selected = widget.selected!;
    final count = widget.rows
        .where((row) => selected.contains(widget.rowId(row)))
        .length;
    final all = count > 0 && count == widget.rows.length;
    return _checkbox(
      tristate: true,
      value: all ? true : (count == 0 ? false : null),
      semanticLabel: ShellWords.of(context).selectAll,
      onChanged: widget.rows.isEmpty ? null : (_) => _toggleAll(all),
    );
  }

  Widget _allRow(BuildContext context) => Padding(
    padding: _sides,
    child: Row(
      children: [
        SizedBox(width: _box, child: _checkAll(context)),
        Flexible(
          child: ExcludeSemantics(
            child: Text(ShellWords.of(context).selectAll),
          ),
        ),
      ],
    ),
  );

  Widget _header(BuildContext context, List<(ItemColumn<T>, double)> columns) {
    final look = LookTokens.of(context);
    return DecoratedBox(
      decoration: BoxDecoration(
        border: Border(bottom: BorderSide(color: look.border)),
      ),
      child: Padding(
        padding: _sides,
        child: Row(
          children: [
            if (_selects) SizedBox(width: _box, child: _checkAll(context)),
            for (final (index, (column, width)) in columns.indexed) ...[
              if (index > 0) const SizedBox(width: _gap),
              SizedBox(width: width, child: _headerCell(context, column)),
            ],
          ],
        ),
      ),
    );
  }

  Widget _headerCell(BuildContext context, ItemColumn<T> column) {
    final look = LookTokens.of(context);
    final sort = widget.sort;
    final sorted = sort != null && sort.column == column.id;
    final asks = column.sortable && widget.onSort != null;
    final label = Text(
      column.label,
      maxLines: 2,
      overflow: TextOverflow.ellipsis,
      textAlign: column.atEnd ? TextAlign.end : TextAlign.start,
      style: Theme.of(context).textTheme.labelMedium?.copyWith(
        color: sorted ? look.text : look.muted,
        fontWeight: sorted ? FontWeight.w700 : null,
      ),
    );
    final content = Container(
      constraints: BoxConstraints(minHeight: 40 - 4 * compactnessOf(context)),
      alignment: column.atEnd
          ? AlignmentDirectional.centerEnd
          : AlignmentDirectional.centerStart,
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Flexible(child: label),
          if (sorted)
            Icon(
              sort.ascending ? Icons.arrow_upward : Icons.arrow_downward,
              size: 14,
              color: look.text,
            ),
        ],
      ),
    );
    return Semantics(
      container: true,
      header: !asks,
      button: asks,
      label: sorted
          ? ShellWords.of(context)
                .sortedBy(column.label, ascending: sort.ascending)
          : column.label,
      excludeSemantics: true,
      onTap: asks ? () => widget.onSort!(column.id) : null,
      child: asks
          ? Material(
              type: MaterialType.transparency,
              child: InkWell(
                onTap: () => widget.onSort!(column.id),
                child: content,
              ),
            )
          : content,
    );
  }

  Widget _item(
    T row,
    String id,
    List<(ItemColumn<T>, double)> columns,
    bool cards,
    bool focused,
  ) => Builder(
    builder: (context) {
      final look = LookTokens.of(context);
      final shell = ShellLook.of(context);
      final selected = widget.selected?.contains(id) ?? false;
      final ring =
          focused &&
          FocusManager.instance.highlightMode == FocusHighlightMode.traditional;
      final radius = BorderRadius.circular(cards ? look.controlRadius : 0);
      final below = widget.below?.call(context, row);
      final line = Border(bottom: BorderSide(color: look.border));
      Widget content = cards
          ? _card(context, row, id, selected)
          : Padding(
              padding: _sides,
              child: _cells(context, row, id, selected, columns),
            );
      if (_acts || widget.onOpenAside != null) {
        content = InkWell(
          onTap: () => _pressed(row),
          borderRadius: radius,
          canRequestFocus: false,
          excludeFromSemantics: true,
          child: content,
        );
      }
      if (widget.onOpenAside != null) {
        content = GestureDetector(
          onTertiaryTapUp: (_) => _aside(row),
          excludeFromSemantics: true,
          child: content,
        );
      }
      content = Semantics(
        container: true,
        explicitChildNodes: true,
        label: widget.rowName?.call(row),
        selected: _selects ? selected : null,
        focusable: _acts ? true : null,
        focused: _acts ? focused : null,
        onTap: _acts ? () => _pressed(row) : null,
        child: Material(
          color: selected
              ? shell.selected
              : cards
              ? look.raised
              : Colors.transparent,
          borderRadius: radius,
          child: DecoratedBox(
            position: DecorationPosition.foreground,
            decoration: BoxDecoration(
              borderRadius: ring || cards ? radius : null,
              border: ring
                  ? Border.all(color: look.accent, width: 2)
                  : cards
                  ? Border.all(color: look.border)
                  : below == null
                  ? line
                  : null,
            ),
            child: content,
          ),
        ),
      );
      if (below == null && !cards) return content;
      return Container(
        padding: EdgeInsets.symmetric(vertical: cards ? 4 : 0),
        decoration: BoxDecoration(border: cards ? null : line),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          mainAxisSize: MainAxisSize.min,
          children: [
            content,
            if (below != null)
              cards ? below : Padding(padding: _sides, child: below),
          ],
        ),
      );
    },
  );

  // No Tab stop: Space on the row does the same.
  Widget _check(BuildContext context, T row, String id, bool selected) =>
      ExcludeFocusTraversal(
        child: _checkbox(
          value: selected,
          semanticLabel: ShellWords.of(context)
              .selectRow(widget.rowName?.call(row)),
          onChanged: (_) => _toggle(id),
        ),
      );

  /// [cell] after its column's name, for a screen reader.
  Widget _named(ItemColumn<T> column, Widget cell) => Semantics(
    container: true,
    label: column.actions ? null : column.label,
    child: cell,
  );

  Widget _cells(
    BuildContext context,
    T row,
    String id,
    bool selected,
    List<(ItemColumn<T>, double)> columns,
  ) => ConstrainedBox(
    constraints: BoxConstraints(minHeight: _leastRow),
    child: Row(
      children: [
        if (_selects)
          SizedBox(width: _box, child: _check(context, row, id, selected)),
        for (final (index, (column, width)) in columns.indexed) ...[
          if (index > 0) const SizedBox(width: _gap),
          SizedBox(
            width: width,
            child: switch (column.cell(context, row)) {
              final cell? => Padding(
                padding: EdgeInsets.symmetric(
                  vertical: 4 - 2 * compactnessOf(context),
                ),
                child: Align(
                  alignment: column.atEnd
                      ? AlignmentDirectional.centerEnd
                      : AlignmentDirectional.centerStart,
                  heightFactor: 1,
                  child: _named(column, cell),
                ),
              ),
              null => null,
            },
          ),
        ],
      ],
    ),
  );

  Widget _card(BuildContext context, T row, String id, bool selected) {
    final theme = Theme.of(context).textTheme;
    final muted = theme.bodySmall?.copyWith(
      color: LookTokens.of(context).muted,
    );
    final fields = [
      if (widget.card == null)
        for (final column in widget.columns)
          if (!column.actions)
            if (column.cell(context, row) case final cell?) (column, cell),
    ];
    final actions = [
      for (final column in widget.columns)
        if (column.actions) ?column.cell(context, row),
    ];
    // The first line is beside the middle of the checkbox, whichever is the higher.
    final line = MediaQuery.textScalerOf(context).scale(20) + 4;
    final above = (_checkSide - line) / 2;
    Widget field(Widget child) =>
        Padding(padding: const EdgeInsets.symmetric(vertical: 2), child: child);
    return Padding(
      padding: EdgeInsetsDirectional.fromSTEB(
        _selects ? 0 : 12,
        _selects ? 0 : 8,
        12,
        8,
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (_selects)
            Padding(
              padding: EdgeInsets.only(top: math.max(0, -above)),
              child: SizedBox(
                width: _box,
                child: _check(context, row, id, selected),
              ),
            ),
          Expanded(
            child: LineEnd(
              gap: _gap,
              lead: _selects ? math.max(0, above) : 0,
              firstLine: line,
              main:
                  widget.card?.call(context, row) ??
                  (fields.isEmpty
                      ? const SizedBox()
                      : field(
                          DefaultTextStyle.merge(
                            style: theme.titleSmall,
                            child: _named(fields.first.$1, fields.first.$2),
                          ),
                        )),
              rest: fields.length < 2
                  ? null
                  : Column(
                      children: [
                        for (final (column, cell) in fields.skip(1))
                          field(
                            Row(
                              crossAxisAlignment: CrossAxisAlignment.baseline,
                              textBaseline: TextBaseline.alphabetic,
                              children: [
                                Expanded(
                                  child: ExcludeSemantics(
                                    child: Text(column.label, style: muted),
                                  ),
                                ),
                                const SizedBox(width: _gap),
                                Expanded(flex: 2, child: _named(column, cell)),
                              ],
                            ),
                          ),
                      ],
                    ),
              end: actions.isEmpty
                  ? null
                  : Wrap(spacing: 8, runSpacing: 4, children: actions),
            ),
          ),
        ],
      ),
    );
  }
}

/// Whether the keyboard's place is at a row, and has the focus.
enum _Mark { none, at, focused }

class _Marks extends ChangeNotifier {
  void tell() => notifyListeners();
}

/// A row, built with its table and when its own [mark] changes.
class _TableRow extends StatefulWidget {
  const _TableRow({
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
  State<_TableRow> createState() => _TableRowState();
}

class _TableRowState extends State<_TableRow> {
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
