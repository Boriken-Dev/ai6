import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import '../text_marks.dart';
import 'brief_head.dart';
import 'focus_mark.dart';
import 'focus_ring.dart';
import 'id_rows.dart';
import 'item_brief.dart';
import 'line_end.dart';
import 'page_action.dart';
import 'reach.dart';
import 'selectable_text_area.dart';
import 'shell_look.dart';
import 'shell_words.dart';
import 'tool_button.dart';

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
    this.menu,
    this.current,
    this.selected,
    this.onSelected,
    this.below,
    this.card,
    this.brief,
    this.footer,
    this.briefPadding,
    this.empty,
    this.cardsBelow = 600,
    this.minRowHeight,
    this.padding = const EdgeInsets.symmetric(horizontal: 12),
    this.scrolls = true,
  }) : assert((selected == null) == (onSelected == null)),
       assert(brief != null || (footer == null && briefPadding == null));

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

  /// The menu of a row: by the right button, a held finger, and the menu key and Shift+F10 for the row the keyboard is at. With
  /// `Steering.arrows` by a held OK too.
  final FutureOr<List<ShellMenuItem>> Function(T row)? menu;

  /// The id of the row that is shown elsewhere, as in a detail beside the table: marked, and not part of [selected].
  final String? current;

  /// The ids selected; with [onSelected], rows have a checkbox.
  final Set<String>? selected;
  final ValueChanged<Set<String>>? onSelected;

  /// What is unfolded under a row, or null.
  final Widget? Function(BuildContext context, T row)? below;

  /// A card's content in place of the labelled cells; the action cells are beside it where it leaves them the width.
  final Widget Function(BuildContext context, T row)? card;

  /// With it a row of a narrow table is brief: what this says of it, and an arrow that unfolds the rest in place,
  /// which is [card] or else the labelled cells of the columns after the first. The arrow to the row's end unfolds it
  /// too, and the one to its start folds it. Null: the whole card.
  final ItemBrief Function(T row)? brief;

  /// At the foot of an unfolded brief row, before the action cells.
  final Widget? Function(BuildContext context, T row)? footer;

  /// Around what a brief row holds; null: [ShellLook.briefPadding], else 12 at the start and 6 above and below.
  final EdgeInsetsGeometry? briefPadding;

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

  final _rows = GlobalKey<IdRowsState>();

  /// The ids of the brief rows that are unfolded.
  final _unfolded = <String>{};

  /// Whether the rows were last built as cards.
  bool _cards = false;

  bool get _selects => widget.selected != null;
  bool get _acts => widget.onOpen != null || _selects;
  bool get _brief => _cards && widget.brief != null;

  /// Whether the keyboard goes through the rows.
  bool get _walks => _acts || widget.menu != null || _brief;

  void _unfold(String id) => setState(() {
    if (!_unfolded.remove(id)) _unfolded.add(id);
  });

  /// Whether there is anything under a brief row to unfold.
  bool _unfolds(T row) =>
      widget.card != null ||
      widget.columns.any((each) => each.actions) ||
      widget.columns.where((each) => !each.actions).length > 1 ||
      widget.footer?.call(context, row) != null;

  /// The keys which go through the rows are [IdRows]'s.
  KeyEventResult _key(KeyEvent event, int at) {
    final step = switch (event.logicalKey) {
      LogicalKeyboardKey.keyJ => 1,
      LogicalKeyboardKey.keyK => -1,
      _ => 0,
    };
    if (step != 0) {
      final to = (at + step).clamp(0, widget.rows.length - 1);
      _rows.currentState!.goTo(widget.rowId(widget.rows[to]));
      return KeyEventResult.handled;
    }
    final row = widget.rows[at];
    if (_brief) {
      // As in a tree: the arrow to the row's end unfolds, the one to its start folds.
      final end = briefKey(context, event.logicalKey);
      final id = widget.rowId(row);
      if (end != null) {
        if (end == _unfolded.contains(id) || (end && !_unfolds(row))) {
          return KeyEventResult.ignored;
        }
        _unfold(id);
        return KeyEventResult.handled;
      }
    }
    if (event is KeyRepeatEvent) return KeyEventResult.ignored;
    if (event.logicalKey == LogicalKeyboardKey.space && _selects) {
      _toggle(widget.rowId(row));
      return KeyEventResult.handled;
    }
    if (isOk(event.logicalKey)) {
      if (widget.onOpen case final open?) {
        open(row);
        return KeyEventResult.handled;
      }
      // A remote has no Space.
      if (_selects && byArrows(context)) {
        _toggle(widget.rowId(row));
        return KeyEventResult.handled;
      }
      if (_brief && widget.onOpen == null) {
        if (_unfolds(row)) _unfold(widget.rowId(row));
        return KeyEventResult.handled;
      }
    }
    return KeyEventResult.ignored;
  }

  void _toggle(String id) {
    final now = {...widget.selected!};
    if (!now.remove(id)) now.add(id);
    widget.onSelected!(now);
  }

  void _selectShown() => widget.onSelected!({
    ...widget.selected!,
    for (final row in widget.rows) widget.rowId(row),
  });

  void _toggleAll(bool all) {
    final shown = widget.rows.map(widget.rowId);
    widget.onSelected!(
      all
          ? widget.selected!.difference(shown.toSet())
          : widget.selected!.union(shown.toSet()),
    );
  }

  void _aside(T row) {
    _rows.currentState!.moveTo(widget.rowId(row));
    widget.onOpenAside!(row);
  }

  void _pressed(T row) {
    final keys = HardwareKeyboard.instance;
    if (widget.onOpenAside != null &&
        (keys.isControlPressed || keys.isMetaPressed)) {
      return _aside(row);
    }
    if (!_acts && !_brief) return;
    _rows.currentState!.takeKeyboard(widget.rowId(row));
    final open = widget.onOpen;
    if (open != null) {
      open(row);
    } else if (_selects) {
      _toggle(widget.rowId(row));
    } else if (_unfolds(row)) {
      _unfold(widget.rowId(row));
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
      final cards = _cards = box.maxWidth < widget.cardsBelow;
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
      final body = widget.rows.isEmpty
          ? widget.empty ?? const SizedBox()
          : IdRows(
              key: _rows,
              ids: [for (final row in widget.rows) widget.rowId(row)],
              leastRow: _leastRow,
              walks: _walks,
              scrolls: widget.scrolls,
              chosen: widget.current,
              padding: _around(cards),
              onKey: _key,
              onSelectAll: _selects ? _selectShown : null,
              menu: widget.menu == null
                  ? null
                  : (index) {
                      final row = widget.rows[index];
                      return () => widget.menu!(row);
                    },
              row: (context, index, {required focused}) {
                final row = widget.rows[index];
                return _item(row, widget.rowId(row), columns, cards, focused);
              },
            );
      final rows = _walks
          ? MetaData(
              metaData: TakesKeys(() => _rows.currentState?.focus()),
              child: body,
            )
          : body;
      final table = Column(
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
      return PartText(child: table);
    },
  );

  double get _leastRow =>
      widget.minRowHeight ?? 44 - 12 * compactnessOf(context);

  /// The table's padding at its sides, which a row in columns has inside, so that its ground and its line reach the edges.
  EdgeInsets get _sides => widget.padding.copyWith(top: 0, bottom: 0);

  /// What of the table's padding is around the rows, with the room a [PageAction] floats over under the last.
  EdgeInsets _around(bool cards) {
    final padding = cards
        ? widget.padding
        : widget.padding.copyWith(left: 0, right: 0);
    final under = widget.scrolls ? PageAction.roomUnderOf(context) : 0.0;
    return padding.copyWith(bottom: padding.bottom + under);
  }

  /// The side of a checkbox: a box of 18 and what a pointer or a finger needs around it.
  double get _checkSide => compactnessOf(context) > .5 ? 32 : 48;

  Widget _checkbox({
    required bool? value,
    required String semanticLabel,
    required ValueChanged<bool?>? onChanged,
    bool tristate = false,
  }) => FocusRing(
    radius: BorderRadius.circular(LookTokens.of(context).controlRadius),
    child: Checkbox(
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
    ),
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
            child: SelectionContainer.disabled(
              child: Text(ShellWords.of(context).selectAll),
            ),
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
          ? FocusRing(
              radius: BorderRadius.circular(look.controlRadius),
              child: Material(
                type: MaterialType.transparency,
                child: InkWell(
                  onTap: () => widget.onSort!(column.id),
                  child: content,
                ),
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
      final current = id == widget.current;
      final ring = focused && focusMarked;
      final radius = BorderRadius.circular(cards ? look.controlRadius : 0);
      final below = widget.below?.call(context, row);
      final line = Border(bottom: BorderSide(color: look.border));
      final brief = cards && widget.brief != null ? widget.brief!(row) : null;
      final name = widget.rowName?.call(row) ?? brief?.name;
      Widget content = brief != null
          ? _briefRow(context, row, id, selected, brief, radius)
          : cards
          ? _card(context, row, id, selected)
          : Padding(
              padding: _sides,
              child: _cells(context, row, id, selected, columns),
            );
      if (current) {
        content = Stack(
          children: [
            content,
            PositionedDirectional(
              key: const ValueKey('current row'),
              start: 0,
              top: cards ? look.controlRadius : 0,
              bottom: cards ? look.controlRadius : 0,
              width: 3,
              child: ColoredBox(color: look.accent),
            ),
          ],
        );
      }
      // A brief row is pressed by its head alone, not by what it unfolds.
      if (brief == null && (_acts || widget.onOpenAside != null)) {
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
      if (widget.menu != null) {
        content = MenuPress(
          onMenu: (at) => _rows.currentState!.openMenuAt(id, at),
          child: content,
        );
      }
      content = Semantics(
        container: true,
        explicitChildNodes: true,
        label: name,
        selected: _selects
            ? selected
            : widget.current == null
            ? null
            : current,
        focusable: _walks ? true : null,
        focused: _walks ? focused : null,
        onTap: _acts || brief != null ? () => _pressed(row) : null,
        customSemanticsActions: widget.menu == null
            ? null
            : menuAction(context, () => _rows.currentState!.openMenu(id)),
        child: Material(
          color: selected || current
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
                  ? Border.all(
                      color: look.focus,
                      width: ShellReach.of(context).ring,
                    )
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
        padding: EdgeInsets.symmetric(
          vertical: brief != null
              ? 3
              : cards
              ? 4
              : 0,
        ),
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

  // No Tab stop: Space on the row does the same. With arrows alone it is one of the row's controls.
  Widget _check(BuildContext context, T row, String id, bool selected) =>
      ExcludeFocusTraversal(
        excluding: !byArrows(context),
        child: _checkbox(
          value: selected,
          semanticLabel: ShellWords.of(context).selectRow(
            widget.rowName?.call(row) ??
                (_brief ? widget.brief!(row).name : null),
          ),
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
                      : _spaced(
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
                          _labelled(context, column, cell),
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

  Widget _spaced(Widget child) =>
      Padding(padding: const EdgeInsets.symmetric(vertical: 2), child: child);

  /// [cell] beside its column's label.
  Widget _labelled(BuildContext context, ItemColumn<T> column, Widget cell) =>
      _spaced(
        Row(
          crossAxisAlignment: CrossAxisAlignment.baseline,
          textBaseline: TextBaseline.alphabetic,
          children: [
            Expanded(
              child: ExcludeSemantics(
                child: Text(
                  column.label,
                  style: Theme.of(context).textTheme.bodySmall
                      ?.copyWith(color: LookTokens.of(context).muted),
                ),
              ),
            ),
            const SizedBox(width: _gap),
            Expanded(flex: 2, child: _named(column, cell)),
          ],
        ),
      );

  Widget _briefRow(
    BuildContext context,
    T row,
    String id,
    bool selected,
    ItemBrief brief,
    BorderRadius radius,
  ) {
    final padding = briefPaddingOf(context, widget.briefPadding);
    final open = _unfolded.contains(id);
    final unfolds = _unfolds(row);
    final pressable = InkWell(
      onTap: () => _pressed(row),
      borderRadius: radius,
      canRequestFocus: false,
      excludeFromSemantics: true,
      child: BriefHead(
        brief: brief,
        padding: padding,
        minHeight: _leastRow,
        open: open,
        onUnfold: unfolds ? () => _unfold(id) : null,
        lead: _selects
            ? SizedBox(width: _box, child: _check(context, row, id, selected))
            : null,
      ),
    );
    if (!open || !unfolds) return pressable;
    final card = widget.card?.call(context, row);
    final actions = [
      for (final column in widget.columns)
        if (column.actions) ?column.cell(context, row),
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      children: [
        pressable,
        BriefBody(
          padding: padding,
          content: [
            ?card,
            if (card == null)
              // The first column is the name, said above.
              for (final column
                  in widget.columns.where((each) => !each.actions).skip(1))
                if (column.cell(context, row) case final cell?)
                  _labelled(context, column, cell),
          ],
          footer: widget.footer?.call(context, row),
          end: actions.isEmpty
              ? null
              : Wrap(spacing: 8, runSpacing: 4, children: actions),
        ),
      ],
    );
  }
}
