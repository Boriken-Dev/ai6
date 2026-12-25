import 'dart:async';

import 'package:flutter/foundation.dart' show listEquals;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../routes/oo_filters.dart'
    show OoFilterChoice, addFilterEntries, routeFieldLabel;
import '../routes/oo_route.dart';
import '../shell/oo_shell.dart' show OoBreakpoints;
import '../theme/oo_tokens.dart';
import 'oo_segments.dart';

/// How tall a table's rows are.
enum OoDensity {
  /// One line, 36 px: twenty rows and more on a screen.
  compact,

  /// Two lines where a table has a second, 56 px.
  comfortable,
}

/// The signed-in person's choices for the density and view of tables.
abstract final class OoTablePreferences {
  static final missionsAsTable = ValueNotifier<bool>(false);
  static final density = ValueNotifier<OoDensity>(OoDensity.comfortable);
  static Object? _owner;
  static void Function(Map<String, Object?>)? _save;

  static void bind(
    Object owner, {
    required OoDensity density,
    required bool missions,
    required void Function(Map<String, Object?>) save,
  }) {
    _owner = owner;
    _save = save;
    OoTablePreferences.density.value = density;
    missionsAsTable.value = missions;
  }

  static void release(Object owner) {
    if (!identical(_owner, owner)) return;
    _owner = null;
    _save = null;
    missionsAsTable.value = false;
    density.value = OoDensity.comfortable;
  }

  static Future<void> chooseMissionsView({required bool table}) async {
    missionsAsTable.value = table;
    _save?.call({
      'appearance': {'missions_as_table': table},
    });
  }

  static Future<void> choose(OoDensity chosen) async {
    density.value = chosen;
    _save?.call({
      'appearance': {'table_density': chosen.name},
    });
  }
}

/// [route] without what a table shows itself (its sort, search and [facets]), for the chips of
/// the page's own filters above it.
OoRoute withoutTableFields(OoRoute route, List<String> facets) => [
  'text',
  'sort',
  'order',
  ...facets,
].fold(route, (route, key) => route.without(key));

/// One column of an [OoDataTable]. Its [id] is what the route's `sort` names.
class OoColumn<T> {
  const OoColumn({
    required this.id,
    required this.label,
    required this.cell,
    this.sortKey,
    this.width,
    this.flex = 1,
    this.defaultVisible = true,
    this.actions = false,
  });

  final String id;
  final String label;

  /// A fixed width; `null` shares what is left by [flex].
  final double? width;
  final int flex;

  /// What clicking the header sorts by; `null` is not sortable. Rows whose key is `null` come last.
  final Comparable<Object>? Function(T row)? sortKey;
  final bool defaultVisible;

  /// Whether the column holds what can be done to a row: on a card it has no label and is drawn
  /// with the others of its kind at the card's end.
  final bool actions;
  final Widget Function(BuildContext context, T row) cell;

  bool get sortable => sortKey != null;
}

/// A way to narrow the rows: the route field [id] holds the values kept, a row passing when it
/// holds any of them.
class OoFacet<T> {
  const OoFacet({
    required this.id,
    required this.label,
    required this.values,
    this.valueLabel,
  });

  /// The route field, such as `handler`.
  final String id;
  final String label;

  /// The values of a row for this facet; a row may hold several (an Agent's roles).
  final List<String> Function(T row) values;

  /// How a value reads in the checklist and on the chip; the value itself by default.
  final String Function(String value)? valueLabel;

  String labelOf(String value) => valueLabel?.call(value) ?? value;
}

/// An action on the selected rows.
class OoBulkAction<T> {
  const OoBulkAction({
    required this.label,
    required this.onSelected,
    this.icon,
    this.enabled,
  });

  final String label;
  final IconData? icon;
  final FutureOr<void> Function(List<T> rows) onSelected;

  /// Whether it applies to these rows; always when `null`.
  final bool Function(List<T> rows)? enabled;
}

/// A saved narrowing offered above the table, such as "Failed".
class OoPreset {
  const OoPreset({
    required this.label,
    required this.apply,
    required this.active,
  });

  final String label;
  final OoRoute Function(OoRoute route) apply;
  final bool Function(OoRoute route) active;
}

/// One entity read in several Operations, shown as one row.
class OoGrouped<T> {
  const OoGrouped(this.row, this.reads);

  /// The first read, which the row's own columns show.
  final T row;

  /// Every read, with the Operation it was read in.
  final List<(String operation, T row)> reads;

  List<String> get operations => [
    for (final (operation, _) in reads) operation,
  ];
}

/// One row per entity of [rows], read as `(operation, row)`: with All Operations an Agent or a
/// Pool repeated in each Operation is one row listing its Operations. Rows keep the order of
/// their first read.
List<OoGrouped<T>> groupByEntity<T>(
  Iterable<(String, T)> rows,
  String Function(T row) entity,
) {
  final grouped = <String, List<(String, T)>>{};
  for (final read in rows) {
    grouped.putIfAbsent(entity(read.$2), () => []).add(read);
  }
  return [for (final reads in grouped.values) OoGrouped(reads.first.$2, reads)];
}

/// Operation names as compact badges, with [detail] saying more (a clearance) when given.
class OoOperationBadges extends StatelessWidget {
  const OoOperationBadges(this.operations, {this.detail, super.key});

  final List<String> operations;
  final String? Function(String operation)? detail;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    return Wrap(
      spacing: 4,
      runSpacing: 2,
      children: [
        for (final operation in operations)
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 1),
            decoration: BoxDecoration(
              border: Border.all(color: tokens.muted),
              borderRadius: BorderRadius.circular(10),
            ),
            child: Text(switch (detail?.call(operation)) {
              final String more => '$operation: $more',
              _ => operation,
            }, style: Theme.of(context).textTheme.labelSmall),
          ),
      ],
    );
  }
}

/// The rows [rows] show under [route]: narrowed by its text and facets, sorted by its sort.
/// What [OoDataTable] shows, apart from the widget, for tests and pages that count.
List<T> narrowRows<T>({
  required List<T> rows,
  required OoRoute route,
  required String Function(T row) searchText,
  required List<OoColumn<T>> columns,
  List<OoFacet<T>> facets = const [],
  (String, bool)? defaultSort,
}) {
  var shown = rows;
  final words = (route['text'] ?? '')
      .toLowerCase()
      .split(RegExp(r'\s+'))
      .where((word) => word.isNotEmpty)
      .toList();
  if (words.isNotEmpty) {
    shown = [
      for (final row in shown)
        if (_holdsAll(searchText(row).toLowerCase(), words)) row,
    ];
  }
  for (final facet in facets) {
    final wanted = route.listOf(facet.id).toSet();
    if (wanted.isEmpty) continue;
    shown = [
      for (final row in shown)
        if (facet.values(row).any(wanted.contains)) row,
    ];
  }
  final sort = route['sort'] ?? defaultSort?.$1;
  final column = columns.where((column) => column.id == sort).firstOrNull;
  final key = column?.sortKey;
  if (key == null) return shown;
  final ascending = route['order'] != null
      ? route['order'] == 'asc'
      : (route['sort'] != null || (defaultSort?.$2 ?? true));
  // Each row's key is read once, not at every comparison of the sort.
  final keyed = [
    for (var i = 0; i < shown.length; i++)
      (i, shown[i], _sortable(key(shown[i]))),
  ];
  keyed.sort((a, b) {
    final order = _compare(a.$3, b.$3, ascending);
    return order != 0 ? order : a.$1.compareTo(b.$1);
  });
  return [for (final (_, row, _) in keyed) row];
}

bool _holdsAll(String text, List<String> words) => words.every(text.contains);

/// A sort key as it is compared: a text without regard to case.
Comparable<Object>? _sortable(Comparable<Object>? key) =>
    key is String ? key.toLowerCase() : key;

/// Compares two keys [_sortable] has been applied to.
int _compare(Comparable<Object>? a, Comparable<Object>? b, bool ascending) {
  if (a == null && b == null) return 0;
  // Rows with nothing to compare come last either way.
  if (a == null) return 1;
  if (b == null) return -1;
  final order = a.compareTo(b);
  return ascending ? order : -order;
}

/// A collection as a table: sortable columns, facet chips that hold several values, a quick
/// search, compact or comfortable rows, cards on a narrow screen, keyboard navigation, and
/// selection with bulk actions. Its state (`sort`, `order`, `text` and each facet) is in the
/// [route], so a view is a link.
class OoDataTable<T> extends StatefulWidget {
  const OoDataTable({
    required this.rows,
    required this.rowId,
    required this.columns,
    required this.route,
    required this.onRoute,
    required this.searchText,
    this.facets = const [],
    this.fieldChoices = const [],
    this.presets = const [],
    this.bulkActions = const [],
    this.defaultSort,
    this.onOpen,
    this.detail,
    this.empty,
    this.noun = 'rows',
    this.cardsBelow = OoBreakpoints.compact,
    this.leading = const [],
    this.narrowed = false,
    this.cardBuilder,
    this.cardActions,
    this.beside = const [],
    super.key,
  });

  /// What [searchText], a sort key or a facet reads that is not in the row, such as names that
  /// load later: the table narrows and sorts again when one of them is no longer equal.
  final List<Object?> beside;

  /// What a row can be asked to do, on a card: drawn together at the card's end, whatever
  /// [cardBuilder] or the columns show above them.
  final Widget? Function(BuildContext context, T row)? cardActions;

  /// Whether the page already narrowed and sorted [rows] by the route (its own rules decide
  /// what a text or a sort means): the table then shows them as given.
  final bool narrowed;

  /// What a row is on a narrow screen instead of the table's card of its columns.
  final Widget Function(BuildContext context, T row)? cardBuilder;

  final List<T> rows;

  /// A row's identity, stable across reads, for selection.
  final String Function(T row) rowId;
  final List<OoColumn<T>> columns;
  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;

  /// What quick search looks in: the words of the row's own text.
  final String Function(T row) searchText;
  final List<OoFacet<T>> facets;

  /// Fields of the route the page narrows by itself, one value each (the page applies them to
  /// [rows]); offered in the same "Add filter" menu as the [facets], so a page has one.
  final List<OoFilterChoice> fieldChoices;
  final List<OoPreset> presets;
  final List<OoBulkAction<T>> bulkActions;

  /// The sort a route without `sort` has, as a column id and whether it ascends.
  final (String, bool)? defaultSort;

  /// Called by Enter, or a tap, on a row.
  final void Function(T row)? onOpen;

  /// A second line under the first column in comfortable rows.
  final Widget Function(BuildContext context, T row)? detail;

  /// Shown instead of the table when there are no rows at all; the page's own empty state.
  final Widget? empty;

  /// What the rows are, for "14 of 42 agents".
  final String noun;

  /// Cards replace the table below this width.
  final double cardsBelow;

  /// Controls placed first in the toolbar, such as a refresh; on cards they join the count's row.
  final List<Widget> leading;

  @override
  State<OoDataTable<T>> createState() => _OoDataTableState<T>();
}

class _OoDataTableState<T> extends State<OoDataTable<T>> {
  final _search = TextEditingController();
  final _searchFocus = FocusNode();
  final _bodyFocus = FocusNode(debugLabel: 'table body');
  Timer? _debounce;
  int _cursor = -1;
  final _selected = <String>{};
  final _hidden = <String>{};
  bool? _cards;

  @override
  void initState() {
    super.initState();
    _search.text = widget.route['text'] ?? '';
    _hidden.addAll([
      for (final column in widget.columns)
        if (!column.defaultVisible) column.id,
    ]);
    OoTablePreferences.density.addListener(_changed);
    HardwareKeyboard.instance.addHandler(_slash);
  }

  @override
  void dispose() {
    HardwareKeyboard.instance.removeHandler(_slash);
    OoTablePreferences.density.removeListener(_changed);
    _debounce?.cancel();
    _search.dispose();
    _searchFocus.dispose();
    _bodyFocus.dispose();
    super.dispose();
  }

  @override
  void didUpdateWidget(OoDataTable<T> oldWidget) {
    super.didUpdateWidget(oldWidget);
    final text = widget.route['text'] ?? '';
    if (_search.text.trim() != text && !_searchFocus.hasFocus) {
      _search.text = text;
    }
    final ids = {for (final row in widget.rows) widget.rowId(row)};
    _selected.removeWhere((id) => !ids.contains(id));
  }

  void _changed() {
    if (mounted) setState(() {});
  }

  /// `/` outside a text field moves to the search.
  bool _slash(KeyEvent event) {
    if (event is! KeyDownEvent || !mounted) return false;
    if (event.logicalKey != LogicalKeyboardKey.slash) return false;
    final focused = FocusManager.instance.primaryFocus?.context;
    if (focused?.widget is EditableText ||
        focused?.findAncestorWidgetOfExactType<EditableText>() != null) {
      return false;
    }
    if (ModalRoute.of(context)?.isCurrent == false) return false;
    _searchFocus.requestFocus();
    return true;
  }

  // What the rows were narrowed from, and the result: kept until the rows, the route (the search,
  // the facets and the sort), the columns, the default sort or what is read beside the rows change.
  // A poll that brings the same rows as a new list finds it as it was.
  List<T>? _from;
  OoRoute? _by;
  List<String>? _byColumns;
  List<String>? _byFacets;
  (String, bool)? _byDefault;
  List<Object?>? _byBeside;
  List<T> _narrowed = const [];

  List<T> get _shown {
    if (widget.narrowed) return widget.rows;
    final rows = widget.rows;
    final columns = [for (final column in widget.columns) column.id];
    final facets = [for (final facet in widget.facets) facet.id];
    final from = _from;
    if (from != null &&
        _by == widget.route &&
        _byDefault == widget.defaultSort &&
        listEquals(_byColumns, columns) &&
        listEquals(_byFacets, facets) &&
        listEquals(_byBeside, widget.beside) &&
        _sameRows(from, rows)) {
      return _narrowed;
    }
    _from = List.of(rows);
    _by = widget.route;
    _byColumns = columns;
    _byFacets = facets;
    _byDefault = widget.defaultSort;
    _byBeside = widget.beside;
    return _narrowed = narrowRows(
      rows: rows,
      route: widget.route,
      searchText: widget.searchText,
      columns: widget.columns,
      facets: widget.facets,
      defaultSort: widget.defaultSort,
    );
  }

  bool _sameRows(List<T> before, List<T> now) {
    if (before.length != now.length) return false;
    for (var i = 0; i < now.length; i++) {
      if (!identical(before[i], now[i])) return false;
    }
    return true;
  }

  void _route(OoRoute route) {
    if (route != widget.route) widget.onRoute(route);
  }

  void _applySearch() {
    final text = _search.text.trim();
    try {
      _route(widget.route.withField('text', text.isEmpty ? null : text));
    } on FormatException {
      // A text the route refuses (too long) is not applied.
    }
  }

  void _typed(String _) {
    _debounce?.cancel();
    _debounce = Timer(const Duration(milliseconds: 350), _applySearch);
  }

  void _sort(OoColumn<T> column) {
    final route = widget.route;
    final current = route['sort'] ?? widget.defaultSort?.$1;
    final ascending = route['order'] != null
        ? route['order'] == 'asc'
        : (route['sort'] != null || (widget.defaultSort?.$2 ?? true));
    if (current != column.id) {
      _route(route.withField('sort', column.id).withField('order', 'asc'));
    } else if (ascending) {
      _route(route.withField('sort', column.id).withField('order', 'desc'));
    } else if (route['sort'] == null) {
      // The default already descends: the next click is the opposite, not nothing.
      _route(route.withField('sort', column.id).withField('order', 'asc'));
    } else {
      _route(route.withField('sort', null).withField('order', null));
    }
  }

  void _toggleFacet(OoFacet<T> facet, String value, bool on) {
    final held = widget.route.listOf(facet.id).toList();
    if (on && !held.contains(value)) held.add(value);
    if (!on) held.remove(value);
    _route(widget.route.withField(facet.id, held));
  }

  List<T> get _selectedRows => [
    for (final row in widget.rows)
      if (_selected.contains(widget.rowId(row))) row,
  ];

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final shown = _shown;
    if (shown.isEmpty) return KeyEventResult.ignored;
    final key = event.logicalKey;
    if (key == LogicalKeyboardKey.arrowDown || key == LogicalKeyboardKey.keyJ) {
      setState(() => _cursor = (_cursor + 1).clamp(0, shown.length - 1));
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.arrowUp || key == LogicalKeyboardKey.keyK) {
      setState(() => _cursor = (_cursor - 1).clamp(0, shown.length - 1));
      return KeyEventResult.handled;
    }
    if (_cursor < 0 || _cursor >= shown.length) return KeyEventResult.ignored;
    if (key == LogicalKeyboardKey.space && widget.bulkActions.isNotEmpty) {
      _toggle(widget.rowId(shown[_cursor]));
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.enter && widget.onOpen != null) {
      widget.onOpen!(shown[_cursor]);
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  void _toggle(String id) => setState(() {
    if (!_selected.remove(id)) _selected.add(id);
  });

  @override
  Widget build(BuildContext context) {
    if (widget.rows.isEmpty && widget.empty != null) return widget.empty!;
    final shown = _shown;
    if (_cursor >= shown.length) _cursor = shown.length - 1;
    final tokens = OoTokens.of(context);
    return LayoutBuilder(
      builder: (context, box) {
        final cards = _cards ?? box.maxWidth < widget.cardsBelow;
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _toolbar(context, shown.length, cards),
            if (widget.presets.isNotEmpty) _presets(),
            if (_selected.isNotEmpty && widget.bulkActions.isNotEmpty)
              _bulkBar(tokens),
            if (!cards) _header(context, tokens, shown),
            Expanded(
              child: shown.isEmpty
                  ? Center(
                      child: Padding(
                        padding: const EdgeInsets.all(24),
                        child: Text(
                          widget.route.filtered
                              ? 'No ${widget.noun} match these filters.'
                              : 'No ${widget.noun}.',
                        ),
                      ),
                    )
                  : Focus(
                      focusNode: _bodyFocus,
                      onKeyEvent: _key,
                      child: ListView.builder(
                        key: PageStorageKey('table-${widget.noun}'),
                        padding: const EdgeInsets.fromLTRB(16, 0, 16, 24),
                        itemCount: shown.length,
                        itemBuilder: (context, index) => cards
                            ? _card(context, tokens, shown, index)
                            : _row(context, tokens, shown, index),
                      ),
                    ),
            ),
          ],
        );
      },
    );
  }

  Widget _toolbar(BuildContext context, int count, bool cards) {
    final route = widget.route;
    final active = [
      for (final facet in widget.facets)
        if (route.listOf(facet.id).isNotEmpty) facet,
    ];
    final idle = [
      for (final facet in widget.facets)
        if (route.listOf(facet.id).isEmpty) facet,
    ];
    final fields = addFilterEntries(
      route: route,
      onRoute: _route,
      choices: widget.fieldChoices,
    );
    final density = OoTablePreferences.density.value;
    Widget search({double? width}) => SizedBox(
      width: width,
      child: TextField(
        key: const ValueKey('table-search'),
        controller: _search,
        focusNode: _searchFocus,
        onChanged: _typed,
        onSubmitted: (_) => _applySearch(),
        decoration: InputDecoration(
          isDense: true,
          prefixIcon: const Icon(Icons.search, size: 18),
          hintText: 'Search ${widget.noun} (/)',
          suffixIcon: _search.text.isEmpty
              ? null
              : IconButton(
                  tooltip: 'Clear search',
                  icon: const Icon(Icons.close, size: 16),
                  onPressed: () {
                    _search.clear();
                    _applySearch();
                  },
                ),
        ),
      ),
    );
    final addFilter = idle.isNotEmpty || fields.isNotEmpty
        ? MenuAnchor(
            builder: (context, controller, _) => TextButton.icon(
              key: const ValueKey('add-filter'),
              onPressed: () =>
                  controller.isOpen ? controller.close() : controller.open(),
              icon: const Icon(Icons.filter_list),
              label: const Text('Add filter'),
            ),
            menuChildren: [
              for (final facet in idle)
                SubmenuButton(
                  menuChildren: _checklist(facet),
                  child: Text(facet.label),
                ),
              ...fields,
            ],
          )
        : null;
    final clear = route.filtered && !widget.narrowed
        ? TextButton(
            key: const ValueKey('clear-filters'),
            onPressed: () => _route(route.cleared),
            child: const Text('Clear filters'),
          )
        : null;
    final countText = Text(
      widget.narrowed
          ? '$count ${widget.noun}'
          : '$count of ${widget.rows.length} ${widget.noun}',
      key: const ValueKey('table-count'),
      style: Theme.of(context).textTheme.labelMedium,
    );
    final viewMode = IconButton(
      key: const ValueKey('view-mode'),
      tooltip: cards ? 'Show as a table' : 'Show as cards',
      icon: Icon(cards ? Icons.table_rows_outlined : Icons.view_agenda),
      onPressed: () => setState(() => _cards = !cards),
    );
    if (cards) {
      // Cards: the search and Add filter share one row, the facets held and the count with
      // the sort and the view choice the next. Density and Columns are of a table only, and
      // the sort a header gives lives in a menu.
      return Padding(
        padding: const EdgeInsets.fromLTRB(16, 8, 16, 4),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Expanded(child: search()),
                if (addFilter != null) ...[const SizedBox(width: 8), addFilter],
              ],
            ),
            if (active.isNotEmpty || clear != null)
              Padding(
                padding: const EdgeInsets.only(top: 4),
                child: Wrap(
                  spacing: 8,
                  runSpacing: 4,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    for (final facet in active)
                      _facetChip(facet, selected: true),
                    ?clear,
                  ],
                ),
              ),
            Row(
              children: [
                Expanded(
                  child: Wrap(
                    spacing: 8,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: [...widget.leading, countText],
                  ),
                ),
                if (!widget.narrowed) _sortMenu(),
                viewMode,
              ],
            ),
          ],
        ),
      );
    }
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 8, 16, 4),
      child: Wrap(
        spacing: 8,
        runSpacing: 4,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          ...widget.leading,
          search(width: 240),
          for (final facet in active) _facetChip(facet, selected: true),
          ?addFilter,
          ?clear,
          countText,
          OoSegments<OoDensity>(
            key: const ValueKey('density'),
            label: 'Row density',
            segments: const [
              ButtonSegment(value: OoDensity.compact, label: Text('Compact')),
              ButtonSegment(
                value: OoDensity.comfortable,
                label: Text('Comfortable'),
              ),
            ],
            selected: density,
            onChanged: (chosen) => unawaited(OoTablePreferences.choose(chosen)),
          ),
          viewMode,
          MenuAnchor(
            builder: (context, controller, _) => IconButton(
              key: const ValueKey('columns'),
              tooltip: 'Columns',
              icon: const Icon(Icons.view_column_outlined),
              onPressed: () =>
                  controller.isOpen ? controller.close() : controller.open(),
            ),
            menuChildren: [
              for (final column in widget.columns)
                CheckboxMenuButton(
                  closeOnActivate: false,
                  value: !_hidden.contains(column.id),
                  onChanged: (on) => setState(() {
                    if (on ?? false) {
                      _hidden.remove(column.id);
                    } else if (_visible.length > 1) {
                      _hidden.add(column.id);
                    }
                  }),
                  child: Text(column.label),
                ),
            ],
          ),
        ],
      ),
    );
  }

  /// The sort a header gives on a table, as a menu for cards: each sortable column both ways.
  /// It writes the route's `sort` and `order` as the header does.
  Widget _sortMenu() {
    final route = widget.route;
    final sort = route['sort'] ?? widget.defaultSort?.$1;
    final ascending = route['order'] != null
        ? route['order'] == 'asc'
        : (route['sort'] != null || (widget.defaultSort?.$2 ?? true));
    return PopupMenuButton<(String?, String?)>(
      key: const ValueKey('sort-menu'),
      tooltip: 'Sort',
      icon: const Icon(Icons.sort),
      onSelected: (choice) => _route(
        route.withField('sort', choice.$1).withField('order', choice.$2),
      ),
      itemBuilder: (context) => [
        for (final column in widget.columns)
          if (column.sortable)
            for (final up in const [true, false])
              CheckedPopupMenuItem(
                key: ValueKey('sort-${column.id}-${up ? 'asc' : 'desc'}'),
                value: (column.id, up ? 'asc' : 'desc'),
                checked: sort == column.id && ascending == up,
                child: Text(
                  '${column.label}, ${up ? 'ascending' : 'descending'}',
                ),
              ),
      ],
    );
  }

  List<OoColumn<T>> get _visible => [
    for (final column in widget.columns)
      if (!_hidden.contains(column.id)) column,
  ];

  /// Every value the rows hold for [facet], and the ones the route keeps, sorted.
  List<String> _options(OoFacet<T> facet) {
    final values = <String>{
      ...widget.route.listOf(facet.id),
      for (final row in widget.rows) ...facet.values(row),
    };
    return values.toList()..sort(
      (a, b) => facet
          .labelOf(a)
          .toLowerCase()
          .compareTo(facet.labelOf(b).toLowerCase()),
    );
  }

  List<Widget> _checklist(OoFacet<T> facet) {
    final held = widget.route.listOf(facet.id);
    return [
      for (final value in _options(facet))
        CheckboxMenuButton(
          key: ValueKey('facet-${facet.id}-$value'),
          closeOnActivate: false,
          value: held.contains(value),
          onChanged: (on) => _toggleFacet(facet, value, on ?? false),
          child: Text(facet.labelOf(value)),
        ),
    ];
  }

  Widget _facetChip(OoFacet<T> facet, {required bool selected}) {
    final held = widget.route.listOf(facet.id);
    return MenuAnchor(
      menuChildren: _checklist(facet),
      builder: (context, controller, _) => InputChip(
        key: ValueKey('facet-chip-${facet.id}'),
        selected: selected,
        label: Text(
          '${facet.label}: ${[for (final value in held) facet.labelOf(value)].join(', ')}',
        ),
        onPressed: () =>
            controller.isOpen ? controller.close() : controller.open(),
        onDeleted: () => _route(widget.route.withField(facet.id, null)),
        deleteButtonTooltipMessage: 'Remove this filter',
      ),
    );
  }

  Widget _presets() => Padding(
    padding: const EdgeInsets.fromLTRB(16, 0, 16, 4),
    child: Wrap(
      spacing: 8,
      children: [
        for (final preset in widget.presets)
          ChoiceChip(
            key: ValueKey('preset-${preset.label}'),
            label: Text(preset.label),
            selected: preset.active(widget.route),
            onSelected: (_) => _route(preset.apply(widget.route)),
          ),
      ],
    ),
  );

  Widget _bulkBar(OoTokens tokens) {
    final rows = _selectedRows;
    return Container(
      key: const ValueKey('bulk-bar'),
      color: tokens.surface,
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 4),
      child: Wrap(
        spacing: 8,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          Text('${rows.length} selected'),
          for (final action in widget.bulkActions)
            OutlinedButton.icon(
              onPressed: action.enabled?.call(rows) == false
                  ? null
                  : () async {
                      await action.onSelected(rows);
                      if (mounted) setState(_selected.clear);
                    },
              icon: action.icon == null ? null : Icon(action.icon, size: 16),
              label: Text(action.label),
            ),
          TextButton(
            onPressed: () => setState(_selected.clear),
            child: const Text('Clear selection'),
          ),
        ],
      ),
    );
  }

  static const _checkWidth = 40.0;

  Widget _header(BuildContext context, OoTokens tokens, List<T> shown) {
    final route = widget.route;
    final sort = route['sort'] ?? widget.defaultSort?.$1;
    final ascending = route['order'] != null
        ? route['order'] == 'asc'
        : (route['sort'] != null || (widget.defaultSort?.$2 ?? true));
    final all =
        shown.isNotEmpty &&
        shown.every((row) => _selected.contains(widget.rowId(row)));
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 16),
      decoration: BoxDecoration(
        border: Border(bottom: BorderSide(color: tokens.muted.withAlpha(80))),
      ),
      child: Row(
        children: [
          if (widget.bulkActions.isNotEmpty)
            SizedBox(
              width: _checkWidth,
              child: Checkbox(
                key: const ValueKey('select-all'),
                value: all,
                onChanged: (on) => setState(() {
                  for (final row in shown) {
                    final id = widget.rowId(row);
                    if (on ?? false) {
                      _selected.add(id);
                    } else {
                      _selected.remove(id);
                    }
                  }
                }),
              ),
            ),
          for (final column in _visible)
            _sized(
              column,
              InkWell(
                key: ValueKey('header-${column.id}'),
                onTap: column.sortable ? () => _sort(column) : null,
                child: Semantics(
                  sortKey: null,
                  label: column.sortable ? 'Sort by ${column.label}' : null,
                  child: Padding(
                    padding: const EdgeInsets.symmetric(vertical: 8),
                    child: Row(
                      children: [
                        Flexible(
                          child: Text(
                            column.label,
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                            style: Theme.of(context).textTheme.labelLarge,
                          ),
                        ),
                        if (sort == column.id)
                          Icon(
                            ascending
                                ? Icons.arrow_upward
                                : Icons.arrow_downward,
                            size: 14,
                          ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }

  Widget _sized(OoColumn<T> column, Widget child) => column.width != null
      ? SizedBox(width: column.width, child: child)
      : Expanded(flex: column.flex, child: child);

  Widget _row(BuildContext context, OoTokens tokens, List<T> shown, int index) {
    final row = shown[index];
    final id = widget.rowId(row);
    final chosen = _selected.contains(id);
    final compact = OoTablePreferences.density.value == OoDensity.compact;
    final visible = _visible;
    return Material(
      key: ValueKey('row-$id'),
      color: index == _cursor
          ? tokens.accent.withAlpha(36)
          : chosen
          ? tokens.surface
          : Colors.transparent,
      child: InkWell(
        onTap: () {
          setState(() => _cursor = index);
          _bodyFocus.requestFocus();
          widget.onOpen?.call(row);
        },
        child: ConstrainedBox(
          constraints: BoxConstraints(minHeight: compact ? 36 : 56),
          child: Row(
            children: [
              if (widget.bulkActions.isNotEmpty)
                SizedBox(
                  width: _checkWidth,
                  child: Checkbox(
                    key: ValueKey('select-$id'),
                    value: chosen,
                    onChanged: (_) => _toggle(id),
                  ),
                ),
              for (final (at, column) in visible.indexed)
                _sized(
                  column,
                  Padding(
                    padding: const EdgeInsets.symmetric(vertical: 4),
                    child: at == 0 && !compact && widget.detail != null
                        ? Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              column.cell(context, row),
                              DefaultTextStyle.merge(
                                style: TextStyle(color: tokens.muted),
                                child: widget.detail!(context, row),
                              ),
                            ],
                          )
                        : column.cell(context, row),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }

  /// One entry of a narrow list: the kit's card, one per entry, its parts an even 8 px apart and
  /// its actions together at its end.
  Widget _card(
    BuildContext context,
    OoTokens tokens,
    List<T> shown,
    int index,
  ) {
    final row = shown[index];
    final id = widget.rowId(row);
    final fields = [
      for (final column in _visible)
        if (!column.actions) column,
    ];
    final Widget body = widget.cardBuilder != null
        ? widget.cardBuilder!(context, row)
        : Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            spacing: 8,
            children: [
              if (fields.isNotEmpty)
                DefaultTextStyle.merge(
                  style: Theme.of(context).textTheme.titleSmall,
                  child: fields.first.cell(context, row),
                ),
              // A field with nothing to show keeps no label: a label with nothing under it says
              // nothing.
              for (final column in fields.skip(1))
                if (column.cell(context, row) case final cell
                    when !_isNothing(cell))
                  Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    spacing: 2,
                    children: [
                      Text(
                        column.label,
                        style: Theme.of(context).textTheme.bodySmall
                            ?.copyWith(color: tokens.muted),
                      ),
                      cell,
                    ],
                  ),
            ],
          );
    final own = widget.cardActions?.call(context, row);
    final shownActions = [
      for (final column in _visible)
        if (column.actions) column.cell(context, row),
      ?own,
    ];
    final Widget? actions = shownActions.isEmpty
        ? null
        : Wrap(
            alignment: WrapAlignment.end,
            crossAxisAlignment: WrapCrossAlignment.center,
            spacing: 4,
            children: shownActions,
          );
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Card(
        key: ValueKey('card-$id'),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: widget.onOpen == null
              ? null
              : () {
                  setState(() => _cursor = index);
                  _bodyFocus.requestFocus();
                  widget.onOpen!(row);
                },
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              spacing: 8,
              children: [
                Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    if (widget.bulkActions.isNotEmpty)
                      Checkbox(
                        key: ValueKey('select-$id'),
                        value: _selected.contains(id),
                        onChanged: (_) => _toggle(id),
                      ),
                    Expanded(child: body),
                  ],
                ),
                if (actions != null)
                  Align(
                    key: ValueKey('card-actions-$id'),
                    alignment: AlignmentDirectional.centerEnd,
                    child: actions,
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// How a route field reads as a chip, for pages that show the table's state elsewhere.
String ooTableFieldLabel(OoRoute route, String key) =>
    routeFieldLabel(route, key);

/// Whether a cell shows nothing: an empty box or an empty text.
bool _isNothing(Widget cell) => switch (cell) {
  SizedBox(child: null, :final width, :final height) =>
    (width ?? 0) == 0 && (height ?? 0) == 0,
  Text(data: final text?, textSpan: null) => text.trim().isEmpty,
  _ => false,
};
