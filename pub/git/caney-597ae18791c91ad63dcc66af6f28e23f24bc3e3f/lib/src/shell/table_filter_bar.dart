import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'back_handler.dart';
import 'dialog.dart';
import 'empty_state.dart';
import 'filter_line.dart';
import 'focus_ring.dart';
import 'item_table.dart';
import 'menu_back.dart';
import 'page_action.dart';
import 'reach.dart';
import 'search_field.dart';
import 'shell_look.dart';
import 'shell_words.dart';
import 'table_filters.dart';
import 'tool_button.dart';

/// A facet with more values than this has a search field over them.
const _manyValues = 12;

/// The width of a phone's window, under which the bar is one row of buttons whatever would fit: a table there is
/// cards, with no headers to sort by.
const _phone = 600.0;

/// The width of a wide bar's search field.
const _searchWidth = 260.0;

/// An action on the currently shown, checked rows.
final class TableAction<T> {
  const TableAction(this.label, {required this.onPressed, this.enabled});

  final String label;
  final ValueChanged<List<T>> onPressed;
  final bool Function(List<T> rows)? enabled;
}

/// The bar's view of the same rows and checked IDs passed to `ItemTable`.
final class TableSelection<T> {
  factory TableSelection({
    required Iterable<T> rows,
    required String Function(T row) rowId,
    required Set<String> selected,
    required VoidCallback onClear,
    List<TableAction<T>> actions = const [],
  }) {
    final hidden = selected.toSet();
    final shown = [
      for (final row in rows)
        if (hidden.remove(rowId(row))) row,
    ];
    return TableSelection._(
      List.unmodifiable(shown),
      hidden.length,
      onClear,
      actions,
    );
  }

  const TableSelection._(
    this.rows,
    this.hiddenCount,
    this.onClear,
    this.actions,
  );

  /// The checked rows that are shown, in the table's order.
  final List<T> rows;

  /// How many checked IDs are of no shown row.
  final int hiddenCount;

  final VoidCallback onClear;
  final List<TableAction<T>> actions;
}

/// The search, facets and row count over a table. The app owns the choices.
class TableFilterBar<T> extends StatefulWidget {
  const TableFilterBar({
    super.key,
    required this.filters,
    required this.onChanged,
    required this.shown,
    required this.total,
    this.facets = const [],
    this.searchable = true,
    this.searchFocus,
    this.folded,
    this.filterLines = 1,
    this.selection,
    this.columns = const [],
    this.sort,
    this.onSort,
    this.tools = const [],
  }) : assert(shown >= 0 && total >= shown),
       assert(filterLines > 0);

  final TableFilters filters;
  final ValueChanged<TableFilters> onChanged;
  final List<TableFacet> facets;
  final int shown;
  final int total;
  final bool searchable;

  /// The app's, to go to the search from a key of its own. Of a folded bar its search button has it, or the field
  /// while that is open; without a search, the filters' button.
  final FocusNode? searchFocus;

  /// Whether the bar is one row of buttons. Null: it is where it has a search, filters or a sort and either its room is
  /// narrower than a phone's 600 or the search and the facets' chips do not fit beside what stands at the end in
  /// [filterLines] lines. True for a table shown as cards at any width.
  final bool? folded;

  /// How many lines the search and the facets' chips may take before the bar folds. Chips of chosen values are not
  /// counted: choosing never folds it.
  final int filterLines;
  final TableSelection<T>? selection;

  /// The table's columns, its sort and what asks for another: folded, a button offers the sortable ones in a menu,
  /// since cards have no header. Wide, the headers do it.
  final List<ItemColumn<T>> columns;
  final ItemSort? sort;
  final ValueChanged<String>? onSort;

  /// The page's own few tools, at the end of the row: `ToolButton`s and `ToolMenu`s. They take more lines where one
  /// is too few.
  final List<Widget> tools;

  @override
  State<TableFilterBar<T>> createState() => _TableFilterBarState<T>();
}

class _TableFilterBarState<T> extends State<TableFilterBar<T>> {
  late final _dialogData = ValueNotifier(widget);

  /// The search field of a folded bar is open over its row.
  bool _searching = false;

  /// The form last built, and the one the last layout found by what fits.
  bool _built = false;
  bool? _measured;
  final _chipWidths = <int, double>{};

  /// One search field, which keeps its text and caret as it goes from one form's place to the other's.
  final _fieldKey = GlobalKey();
  FocusNode? _own;

  /// The search's node: its button's, and the field's while that is open.
  FocusNode get _search =>
      widget.searchFocus ?? (_own ??= FocusNode(debugLabel: 'search'));

  void _openSearch() {
    // The field takes the button's node: one that has the focus already opens no keyboard.
    _search.unfocus();
    setState(() => _searching = true);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && _searching) _search.requestFocus();
    });
  }

  void _laidOut(bool folded) {
    if (mounted && folded != _measured) setState(() => _measured = folded);
  }

  void _closeSearch() {
    setState(() => _searching = false);
    // Once the button is there again.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _search.requestFocus();
    });
  }

  /// The [PageAction] above, where there is one, and whether this bar draws its button.
  PageActionScope? _action;
  bool _acts = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final action = context
        .dependOnInheritedWidgetOfExactType<PageActionScope>();
    if (action?.state != _action?.state) _action?.state.release(this);
    _action = action;
    _acts = action != null && action.state.claim(this) && action.inRow;
  }

  List<ShellMenuItem> _sortItems(ShellWords words) => [
    for (final column in widget.columns)
      if (column.sortable)
        ShellMenuItem(
          label: column.label,
          checked: widget.sort?.column == column.id,
          semanticsLabel: widget.sort?.column == column.id
              ? words.sortedBy(column.label, ascending: widget.sort!.ascending)
              : null,
          trailing: widget.sort?.column == column.id
              ? Icon(
                  widget.sort!.ascending
                      ? Icons.arrow_upward
                      : Icons.arrow_downward,
                  size: 16,
                )
              : null,
          onPressed: () => widget.onSort?.call(column.id),
        ),
  ];

  @override
  void didUpdateWidget(TableFilterBar<T> oldWidget) {
    super.didUpdateWidget(oldWidget);
    // The open dialog is in the Navigator's overlay, outside this build.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _dialogData.value = widget;
    });
  }

  @override
  void dispose() {
    _action?.state.release(this);
    _dialogData.dispose();
    _own?.dispose();
    super.dispose();
  }

  void _change(TableFilters next) {
    if (mounted && widget.filters != next) widget.onChanged(next);
  }

  void _clear() => _change(const TableFilters.empty());

  void _remove(String id, String value) {
    if (!mounted) return;
    _change(
      widget.filters.withValues(
        id,
        {...?widget.filters.chosen[id]}..remove(value),
      ),
    );
  }

  void _pick(TableFacet facet, String value) {
    if (!mounted) return;
    final picks = widget.filters.chosen[facet.id] ?? const <String>{};
    if (picks.contains(value)) {
      _remove(facet.id, value);
    } else {
      _change(
        widget.filters.withValues(facet.id, {
          if (facet.multiple) ...picks,
          value,
        }),
      );
    }
  }

  void _open(BuildContext context, [TableFacet? facet]) {
    _dialogData.value = widget;
    unawaited(
      showShellDialog<void>(
        context,
        selectableText: false,
        builder: (context) => ValueListenableBuilder(
          valueListenable: _dialogData,
          builder: (context, data, _) {
            final words = ShellWords.of(context);
            final field = facet == null
                ? null
                : data.facets
                          .where((item) => item.id == facet.id)
                          .firstOrNull ??
                      TableFacet(facet.id, label: facet.label);
            final long = field != null && field.values.length > _manyValues;
            return ShellDialog(
              title: field?.label ?? words.filters,
              // A long list scrolls under its search, in a height that stays as the values narrow.
              scrolls: !long,
              body: field == null
                  ? _dialogFilters(context, data)
                  : long
                  ? Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 20),
                      child: SizedBox(
                        height: 400,
                        child: _options(context, field, data.filters),
                      ),
                    )
                  : _options(context, field, data.filters),
              actions: [
                _button(
                  context,
                  words.closeDialog,
                  () => Navigator.of(context).pop(),
                ),
              ],
            );
          },
        ),
      ),
    );
  }

  /// The values of [facet] as the boxes of its dialog.
  Widget _options(
    BuildContext context,
    TableFacet facet,
    TableFilters filters,
  ) {
    final look = LookTokens.of(context);
    final words = ShellWords.of(context);
    return _FacetValues(
      key: ValueKey(facet.id),
      facet: facet,
      chosen: filters.chosen[facet.id] ?? const <String>{},
      scrolls: facet.values.length > _manyValues,
      searchAtOnce:
          !byArrows(context) &&
          FocusManager.instance.highlightMode == FocusHighlightMode.traditional,
      entry: (context, value, checked, _) => FocusRing(
        key: ValueKey(value.id),
        radius: BorderRadius.circular(look.controlRadius),
        child: CheckboxListTile(
          value: checked,
          onChanged: (_) => _pick(facet, value.id),
          contentPadding: EdgeInsets.zero,
          controlAffinity: ListTileControlAffinity.leading,
          activeColor: look.accent,
          checkColor: look.onAccent,
          title: Text(
            words.facetValueCount(value.label, value.count),
            style: TextStyle(color: look.text),
          ),
        ),
      ),
    );
  }

  /// What narrows the rows, as the folded bar's dialog shows it.
  Widget _dialogFilters(BuildContext context, TableFilterBar<T> data) => _wrap([
    for (final facet in data.facets)
      _FacetChip(
        key: ValueKey(facet.id),
        facet: facet,
        chosen: data.filters.chosen[facet.id] ?? const <String>{},
        menu: false,
        onDialog: () => _open(context, facet),
        onPick: (value) => _pick(facet, value),
      ),
    ..._valueChips(context, data),
    if (data.filters.activeCount > 0)
      _button(context, ShellWords.of(context).clearFilters, _clear),
  ]);

  /// A wide line's search and chips. They are built in a folded bar too, unseen, for the layout to measure.
  Widget _wideFilters(BuildContext context, {required bool folded}) {
    final words = ShellWords.of(context);
    final filters = widget.filters;
    Widget away(Widget child) => ExcludeFocus(excluding: folded, child: child);
    return SingleChildScrollView(
      primary: false,
      child: _wrap([
        if (widget.searchable && !(folded && _searching))
          SizedBox(
            width: _searchWidth,
            child: away(_field(folded: folded)),
          ),
        for (final (at, facet) in widget.facets.indexed)
          MeasuredChip(
            key: ValueKey(facet.id),
            widths: _chipWidths,
            at: at,
            child: away(
              _FacetChip(
                facet: facet,
                chosen: filters.chosen[facet.id] ?? const <String>{},
                menu: true,
                onDialog: () => _open(context, facet),
                onPick: (value) => _pick(facet, value),
              ),
            ),
          ),
        if (!widget.searchable && filters.query.trim().isNotEmpty)
          away(_queryChip(context, filters)),
        for (final chip in _valueChips(context, widget)) away(chip),
        if (filters.activeCount > 0)
          away(_button(context, words.clearFilters, _clear)),
      ]),
    );
  }

  Widget _field({required bool folded}) => _FilterSearch(
    key: _fieldKey,
    query: widget.filters.query,
    // Folded and shut, the node is the search button's.
    focusNode: folded && !_searching ? null : _search,
    onSubmitted: folded ? _closeSearch : null,
    onChanged: (text) {
      if (mounted) _change(widget.filters.withQuery(text));
    },
  );

  Widget _queryChip(BuildContext context, TableFilters filters) {
    final words = ShellWords.of(context);
    return _removal(
      context,
      words.filterValue(words.search, filters.query),
      () {
        if (mounted) _change(widget.filters.withQuery(''));
      },
    );
  }

  List<Widget> _valueChips(BuildContext context, TableFilterBar<T> data) {
    final words = ShellWords.of(context);
    final facets = {for (final facet in data.facets) facet.id: facet};
    final labels = {
      for (final facet in data.facets)
        facet.id: {for (final value in facet.values) value.id: value.label},
    };
    return [
      for (final MapEntry(key: id, value: values)
          in data.filters.chosen.entries)
        for (final value in values)
          _removal(
            context,
            words.filterValue(
              facets[id]?.label ?? id,
              labels[id]?[value] ?? value,
            ),
            () => _remove(id, value),
            key: ValueKey((id, value)),
          ),
    ];
  }

  /// The bar's line: the search, the chips, the count and the tools when wide; folded, the count and buttons, or the
  /// search over them.
  Widget _line(
    BuildContext context,
    double width, {
    required bool folded,
    required bool foldable,
    required bool sorts,
    required bool holds,
  }) {
    final words = ShellWords.of(context);
    final filters = widget.filters;
    final chosen = filters.chosen.values.fold(0, (sum, v) => sum + v.length);
    final open = folded && _searching && widget.searchable;
    final scaler = MediaQuery.textScalerOf(context);
    final most = TextPainter(
      text: TextSpan(
        text: words.filteredRows(widget.total, widget.total),
        style: DefaultTextStyle.of(context).style
            .merge(Theme.of(context).textTheme.bodySmall),
      ),
      textDirection: Directionality.of(context),
      textScaler: scaler,
    )..layout();
    final countWidth = most.width;
    most.dispose();
    Widget part(FilterPart part, Object key, Widget child) =>
        FilterSlot(part, key: ValueKey(key), child: child);
    // A button of the line has a finger's room round it.
    Widget button(FilterPart as, Object key, bool away, Widget child) => part(
      as,
      key,
      FingerTargets(
        child: ExcludeFocus(excluding: away, child: child),
      ),
    );
    final away = !folded || open;
    return FilterLine(
      folded: widget.folded,
      foldable: foldable,
      narrow: width < _phone,
      filterLines: widget.filterLines,
      searchWidth: widget.searchable ? _searchWidth : 0,
      chips: widget.facets.length,
      chipWidths: _chipWidths,
      countWidth: countWidth,
      // The same height with the search open and shut, so that no row of the table moves.
      least: math.max(
        math.max(40.0, ToolButton.sizeOf(context)),
        scaler.scale(20) + 16,
      ),
      touch: ToolButton.sizeOf(context) >= 40 ? kMinInteractiveDimension : 0,
      holdsBelow: holds,
      direction: Directionality.of(context),
      built: folded,
      onFold: _laidOut,
      children: [
        part(
          FilterPart.filters,
          'filters',
          _wideFilters(context, folded: folded),
        ),
        part(
          FilterPart.count,
          'count',
          _status(context, words.filteredRows(widget.shown, widget.total)),
        ),
        if (widget.searchable)
          button(
            FilterPart.button,
            'search',
            away,
            ToolButton(
              icon: Icons.search,
              tooltip: words.search,
              focusNode: folded && !open ? _search : null,
              onPressed: _openSearch,
            ),
          ),
        if (widget.facets.isNotEmpty)
          button(
            FilterPart.button,
            'facets',
            away,
            ToolButton(
              icon: Icons.filter_list,
              tooltip: chosen == 0 ? words.filters : words.filtersCount(chosen),
              selected: chosen > 0 ? true : null,
              focusNode: folded && !widget.searchable
                  ? widget.searchFocus
                  : null,
              onPressed: () => _open(context),
            ),
          ),
        if (sorts)
          button(
            FilterPart.button,
            'sort',
            away,
            ToolMenu(
              icon: Icons.sort,
              tooltip: words.tableSort,
              items: () => _sortItems(words),
            ),
          ),
        for (final (at, tool) in widget.tools.indexed)
          button(FilterPart.tool, ('tool', tool.key ?? at), open, tool),
        if (_acts) ...[
          part(
            FilterPart.wideAction,
            'action',
            ExcludeFocus(
              excluding: folded,
              child: _action!.button(context, folded: false),
            ),
          ),
          button(
            FilterPart.foldedAction,
            'folded action',
            away,
            _action!.button(context, folded: true),
          ),
        ],
        if (open) ...[
          part(
            FilterPart.field,
            'field',
            Focus(
              canRequestFocus: false,
              skipTraversal: true,
              includeSemantics: false,
              // The field takes the Escape that empties it.
              onKeyEvent: (_, event) {
                if (event is! KeyDownEvent ||
                    event.logicalKey != LogicalKeyboardKey.escape) {
                  return KeyEventResult.ignored;
                }
                _closeSearch();
                return KeyEventResult.handled;
              },
              child: _field(folded: true),
            ),
          ),
          button(
            FilterPart.close,
            'close',
            false,
            ToolButton(
              icon: Icons.check,
              tooltip: words.closeSearch,
              onPressed: _closeSearch,
            ),
          ),
        ],
      ],
    );
  }

  /// What holds, under a folded bar's row.
  List<Widget> _holds(BuildContext context) {
    final words = ShellWords.of(context);
    final filters = widget.filters;
    final open = _searching && widget.searchable;
    return [
      if (!open && filters.query.trim().isNotEmpty)
        _queryChip(context, filters),
      ..._valueChips(context, widget),
      if (filters.activeCount > 1) _button(context, words.clearFilters, _clear),
    ];
  }

  /// [folded]: its buttons are no higher than the row whose place it takes, so that a tick moves no row.
  Widget _selection(
    BuildContext context,
    TableSelection<T> selection, {
    required bool folded,
  }) {
    final words = ShellWords.of(context);
    final rows = selection.rows;
    return _wrap([
      if (rows.isNotEmpty)
        _status(context, words.tableSelectedCount(rows.length)),
      if (selection.hiddenCount > 0)
        _status(context, words.tableHiddenSelection(selection.hiddenCount)),
      if (rows.isNotEmpty)
        for (final action in selection.actions)
          _button(
            context,
            action.label,
            action.enabled?.call(rows) == false
                ? null
                : () => action.onPressed(rows),
            close: folded,
          ),
      _button(
        context,
        words.clearTableSelection,
        selection.onClear,
        close: folded,
      ),
    ]);
  }

  @override
  Widget build(BuildContext context) {
    final look = LookTokens.of(context);
    final selection = widget.selection;
    return ColoredBox(
      color: look.surface,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12),
        child: LayoutBuilder(
          builder: (context, room) {
            final sorts =
                widget.onSort != null &&
                widget.columns.any((each) => each.sortable);
            final foldable =
                widget.searchable || widget.facets.isNotEmpty || sorts;
            final width = room.maxWidth + 24;
            final folded =
                widget.folded ??
                (foldable && (width < _phone || (_measured ?? false)));
            if (folded != _built) {
              // What is being typed stays in sight as the bar folds.
              _searching = folded && widget.searchable && _search.hasFocus;
              _built = folded;
            }
            final selecting = selection != null && selection.rows.isNotEmpty;
            final holds = folded ? _holds(context) : const <Widget>[];
            final filtering = _line(
              context,
              width,
              folded: folded,
              foldable: foldable,
              sorts: sorts,
              holds: holds.isNotEmpty,
            );
            const under = EdgeInsets.only(bottom: 4);
            final column = Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                // The filters keep their room under the selection, so that ticking a row moves no row.
                Stack(
                  alignment: AlignmentDirectional.centerStart,
                  children: [
                    Visibility(
                      visible: !selecting,
                      maintainSize: true,
                      maintainAnimation: true,
                      maintainState: true,
                      child: filtering,
                    ),
                    if (selecting)
                      Padding(
                        padding: const EdgeInsets.symmetric(vertical: 4),
                        child: _selection(context, selection, folded: folded),
                      ),
                  ],
                ),
                if (holds.isNotEmpty)
                  Padding(padding: under, child: _wrap(holds)),
                if (!selecting && (selection?.hiddenCount ?? 0) > 0)
                  Padding(
                    padding: under,
                    child: _selection(context, selection!, folded: folded),
                  ),
              ],
            );
            return BackHandler(
              onBack: folded && _searching ? _closeSearch : null,
              child: column,
            );
          },
        ),
      ),
    );
  }
}

/// Goes in the table's `empty` slot. [total] is the count before filtering.
Widget tableFilterEmpty({
  required TableFilters filters,
  required int total,
  required ValueChanged<TableFilters> onChanged,
  Widget? empty,
}) => Builder(
  builder: (context) {
    final words = ShellWords.of(context);
    if (total == 0 || filters.activeCount == 0) {
      return empty ?? EmptyState(title: words.tableNoRows);
    }
    return EmptyState(
      icon: Icons.filter_list_off,
      title: words.tableNoMatches,
      actions: [
        _button(
          context,
          words.clearFilters,
          () => onChanged(const TableFilters.empty()),
        ),
      ],
    );
  },
);

/// A facet's chip. In the bar its values open under it, but in a dialog where arrows steer.
class _FacetChip extends StatefulWidget {
  const _FacetChip({
    super.key,
    required this.facet,
    required this.chosen,
    required this.menu,
    required this.onDialog,
    required this.onPick,
  });

  final TableFacet facet;
  final Set<String> chosen;
  final bool menu;
  final VoidCallback onDialog;
  final ValueChanged<String> onPick;

  @override
  State<_FacetChip> createState() => _FacetChipState();
}

class _FacetChipState extends State<_FacetChip> {
  final _menu = MenuController();
  final _node = FocusNode(debugLabel: 'facet');
  final _inside = FocusScopeNode(debugLabel: 'facet menu');

  /// The chip had the focus as its menu opened, so a key opened it.
  bool _keyed = false;

  @override
  void dispose() {
    _node.dispose();
    _inside.dispose();
    super.dispose();
  }

  void _press() {
    if (_menu.isOpen) {
      _menu.close();
    } else if (!widget.menu || byArrows(context)) {
      widget.onDialog();
    } else {
      // The menu's children are built with it, so before it opens.
      setState(() => _keyed = _node.hasPrimaryFocus);
      _menu.open();
    }
  }

  void _pick(String value) {
    if (!widget.facet.multiple) {
      _menu.close();
      _node.requestFocus();
    }
    widget.onPick(value);
  }

  @override
  Widget build(BuildContext context) {
    final selected = widget.chosen.isNotEmpty;
    Widget chip(BuildContext context) => MergeSemantics(
      child: Semantics(
        selected: selected,
        child: _chip(
          context,
          widget.facet.label,
          Icons.expand_more,
          widget.facet.values.isEmpty && !selected ? null : _press,
          selected: selected,
          focusNode: _node,
        ),
      ),
    );
    if (!widget.menu) return chip(context);
    return BackMenuAnchor(
      controller: _menu,
      childFocusNode: _node,
      onClose: () {
        // Escape, a choice or Back: the keyboard does not go with the menu.
        if (_inside.hasFocus) _node.requestFocus();
      },
      menuChildren: [
        FocusScope(
          node: _inside,
          child: _FacetMenu(
            facet: widget.facet,
            chosen: widget.chosen,
            keyed: _keyed,
            scope: _inside,
            onPick: _pick,
          ),
        ),
      ],
      builder: (context, _, _) => chip(context),
    );
  }
}

/// The open menu of a facet, as wide as its longest value.
class _FacetMenu extends StatefulWidget {
  const _FacetMenu({
    required this.facet,
    required this.chosen,
    required this.keyed,
    required this.scope,
    required this.onPick,
  });

  final TableFacet facet;
  final Set<String> chosen;
  final bool keyed;
  final FocusScopeNode scope;
  final ValueChanged<String> onPick;

  @override
  State<_FacetMenu> createState() => _FacetMenuState();
}

class _FacetMenuState extends State<_FacetMenu> {
  /// Settled as it opens, so that nothing moves under a pointer.
  double? _width;

  late final bool _long = widget.facet.values.length > _manyValues;
  late final bool _typing =
      _long &&
      FocusManager.instance.highlightMode == FocusHighlightMode.traditional;

  @override
  void initState() {
    super.initState();
    // Escape is the menu's only with the focus in it.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && !widget.scope.hasFocus && !widget.keyed) {
        widget.scope.requestFocus();
      }
    });
  }

  double _measure(BuildContext context) {
    final painter = TextPainter(
      textDirection: Directionality.of(context),
      textScaler: MediaQuery.textScalerOf(context),
    );
    final style = Theme.of(context).textTheme.bodyMedium;
    var widest = 0.0;
    for (final value in widget.facet.values) {
      painter
        ..text = TextSpan(text: '${value.label}${value.count}', style: style)
        ..layout();
      widest = math.max(widest, painter.width);
    }
    painter.dispose();
    final most = math.min(480.0, MediaQuery.sizeOf(context).width - 32);
    // The check's room, the gap before the count and the two sides.
    return math.max(240, math.min(widest + 76, most));
  }

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    final look = LookTokens.of(context);
    final width = _width ??= _measure(context);
    final style = menuRowStyle(context, width);
    final counted = Theme.of(context).textTheme.bodySmall
        ?.copyWith(color: look.muted);
    return SizedBox(
      width: width,
      child: ConstrainedBox(
        constraints: BoxConstraints(
          maxHeight: math.min(400, MediaQuery.sizeOf(context).height * .6),
        ),
        child: _FacetValues(
          facet: widget.facet,
          chosen: widget.chosen,
          scrolls: true,
          inMenu: true,
          searchAtOnce: _typing,
          entry: (context, value, checked, first) => MenuRow(
            key: ValueKey(value.id),
            style: style,
            fills: true,
            enters: first && widget.keyed && !_typing,
            close: () {},
            item: ShellMenuItem(
              label: value.label,
              semanticsLabel: words.facetValueCount(value.label, value.count),
              checked: checked,
              trailing: Text('${value.count}', style: counted),
              onPressed: () => widget.onPick(value.id),
            ),
          ),
        ),
      ),
    );
  }
}

/// A facet's values, the chosen first as it opens and each in its place from then on, under a search field where
/// there are many.
class _FacetValues extends StatefulWidget {
  const _FacetValues({
    super.key,
    required this.facet,
    required this.chosen,
    required this.entry,
    required this.scrolls,
    this.inMenu = false,
    this.searchAtOnce = false,
  });

  final TableFacet facet;
  final Set<String> chosen;
  final Widget Function(
    BuildContext context,
    TableFacetValue value,
    bool checked,
    bool first,
  )
  entry;

  /// Whether it scrolls itself, in the height it is given.
  final bool scrolls;
  final bool inMenu, searchAtOnce;

  @override
  State<_FacetValues> createState() => _FacetValuesState();
}

class _FacetValuesState extends State<_FacetValues> {
  /// In the order shown.
  final _values = <String, TableFacetValue>{};
  final _field = FocusNode(debugLabel: 'facet search');
  var _query = '';

  @override
  void initState() {
    super.initState();
    final given = {for (final value in widget.facet.values) value.id: value};
    for (final MapEntry(key: id, :value) in given.entries) {
      if (widget.chosen.contains(id)) _values[id] = value;
    }
    for (final id in widget.chosen) {
      _values.putIfAbsent(id, () => given[id] ?? TableFacetValue(id));
    }
    _take();
    if (widget.searchAtOnce && _values.length > _manyValues) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _field.requestFocus();
      });
    }
  }

  @override
  void didUpdateWidget(_FacetValues oldWidget) {
    super.didUpdateWidget(oldWidget);
    _take();
  }

  /// The counts of now. A value that is gone stays, with none.
  void _take() {
    final given = {for (final value in widget.facet.values) value.id: value};
    for (final MapEntry(key: id, value: old) in _values.entries.toList()) {
      _values[id] =
          given[id] ?? TableFacetValue(id, label: old.label, count: 0);
    }
    for (final value in given.values) {
      _values[value.id] = value;
    }
  }

  @override
  void dispose() {
    _field.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final words = foldForSearch(_query).trim().split(RegExp(r'\s+'));
    final shown = [
      for (final value in _values.values)
        if (words.every(foldForSearch(value.label).contains)) value,
    ];
    final Widget list = shown.isEmpty
        ? Padding(
            padding: const EdgeInsets.all(12),
            child: _status(context, ShellWords.of(context).facetNothing),
          )
        : Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final (index, value) in shown.indexed)
                widget.entry(
                  context,
                  value,
                  widget.chosen.contains(value.id),
                  index == 0,
                ),
            ],
          );
    if (!widget.scrolls) return list;
    Widget? search;
    if (_values.length > _manyValues) {
      search = SearchField(
        focusNode: _field,
        onChanged: (text) => setState(() => _query = text),
      );
      // A menu takes the arrows for its entries: along the line they are the field's.
      if (widget.inMenu) search = _caretKeys(search);
    }
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (search != null)
          Padding(
            padding: widget.inMenu
                ? const EdgeInsets.fromLTRB(12, 0, 12, 8)
                : const EdgeInsets.only(bottom: 8),
            child: search,
          ),
        Flexible(child: SingleChildScrollView(primary: false, child: list)),
      ],
    );
  }
}

Widget _caretKeys(Widget field) {
  // In a browser the caret is moved by the browser itself, which needs the key.
  Intent along({required bool forward}) => kIsWeb
      ? const DoNothingAndStopPropagationTextIntent()
      : ExtendSelectionByCharacterIntent(
          forward: forward,
          collapseSelection: true,
        );
  return Shortcuts(
    shortcuts: {
      const SingleActivator(LogicalKeyboardKey.arrowLeft): along(
        forward: false,
      ),
      const SingleActivator(LogicalKeyboardKey.arrowRight): along(
        forward: true,
      ),
      const SingleActivator(
        LogicalKeyboardKey.arrowUp,
      ): const DirectionalFocusIntent(
        TraversalDirection.up,
        ignoreTextFields: false,
      ),
      const SingleActivator(
        LogicalKeyboardKey.arrowDown,
      ): const DirectionalFocusIntent(
        TraversalDirection.down,
        ignoreTextFields: false,
      ),
    },
    child: field,
  );
}

class _FilterSearch extends StatefulWidget {
  const _FilterSearch({
    super.key,
    required this.query,
    required this.onChanged,
    this.focusNode,
    this.onSubmitted,
  });

  final String query;
  final ValueChanged<String> onChanged;
  final FocusNode? focusNode;
  final VoidCallback? onSubmitted;

  @override
  State<_FilterSearch> createState() => _FilterSearchState();
}

class _FilterSearchState extends State<_FilterSearch> {
  late final _text = TextEditingController(text: widget.query);

  @override
  void didUpdateWidget(_FilterSearch oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.query != oldWidget.query && widget.query != _text.text) {
      _text.value = TextEditingValue(
        text: widget.query,
        selection: TextSelection.collapsed(offset: widget.query.length),
      );
    }
  }

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SearchField(
    controller: _text,
    focusNode: widget.focusNode,
    onChanged: widget.onChanged,
    onSubmitted: widget.onSubmitted == null
        ? null
        : (_) => widget.onSubmitted!(),
  );
}

Wrap _wrap(List<Widget> children) => Wrap(
  spacing: 8,
  runSpacing: 4,
  crossAxisAlignment: WrapCrossAlignment.center,
  children: children,
);

Widget _status(BuildContext context, String label) => Semantics(
  liveRegion: true,
  child: Text(
    label,
    style: Theme.of(context).textTheme.bodySmall
        ?.copyWith(color: LookTokens.of(context).muted),
  ),
);

/// [close]: without the room for a finger above and below what it draws.
Widget _button(
  BuildContext context,
  String label,
  VoidCallback? onPressed, {
  bool close = false,
}) => TextButton(
  onPressed: onPressed,
  style: ButtonStyle(
    tapTargetSize: close ? MaterialTapTargetSize.shrinkWrap : null,
    foregroundColor: WidgetStateProperty.resolveWith(
      (states) => states.contains(WidgetState.disabled)
          ? null
          : LookTokens.of(context).accent,
    ),
    side: ringSide(context, themed: TextButtonTheme.of(context).style),
  ),
  child: Text(label),
);

Widget _removal(
  BuildContext context,
  String label,
  VoidCallback remove, {
  Key? key,
}) => Tooltip(
  key: key,
  message: ShellWords.of(context).removeFilterValue(label),
  excludeFromSemantics: true,
  child: _chip(
    context,
    label,
    Icons.close,
    remove,
    selected: true,
    semanticsLabel: ShellWords.of(context).removeFilterValue(label),
  ),
);

Widget _chip(
  BuildContext context,
  String label,
  IconData icon,
  VoidCallback? onPressed, {
  bool selected = false,
  String? semanticsLabel,
  FocusNode? focusNode,
}) {
  final look = LookTokens.of(context);
  final shell = ShellLook.of(context);
  final ring = ringSide(context);
  return OutlinedButton.icon(
    onPressed: onPressed,
    focusNode: focusNode,
    icon: Icon(icon, size: 18),
    label: Text(label, semanticsLabel: semanticsLabel),
    iconAlignment: IconAlignment.end,
    style:
        OutlinedButton.styleFrom(
          shape: const StadiumBorder(),
          backgroundColor: selected ? shell.selected : look.surface,
          foregroundColor: selected ? shell.onSelected : look.text,
          disabledForegroundColor: look.muted,
          visualDensity: look.density,
          tapTargetSize: MaterialTapTargetSize.padded,
        ).copyWith(
          side: WidgetStateProperty.resolveWith(
            (states) => ring.resolve(states) ?? BorderSide(color: look.border),
          ),
        ),
  );
}
