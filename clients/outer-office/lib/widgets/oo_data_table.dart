import 'dart:async';

import 'package:caney/shell.dart'
    show ItemColumn, ItemTable, SegmentOption, SegmentedChoice;
import 'package:flutter/foundation.dart' show listEquals;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../assistant/pages.dart' show openLink;
import '../routes/oo_filters.dart'
    show OoFilterChoice, OoFilterMenu, addFilterEntries, routeFieldLabel;
import '../routes/oo_route.dart';
import '../shell/oo_shell.dart' show OoBreakpoints;
import '../theme/oo_tokens.dart';
import 'in_one_piece.dart';
import 'in_terminal.dart';
import 'oo_phone.dart';
import 'oo_search_field.dart';

/// How tall a table's rows are.
enum OoDensity {
  /// One line: caney's height for a pointer, twenty rows and more on a screen.
  compact,

  /// Two lines where a table has a second, a finger's height everywhere.
  comfortable;

  /// The one density rule of the app, caney's `LookTokens.density`, which sizes rows, tab strips,
  /// tool buttons, panel bars and rail entries alike. Compact is caney's own pointer and finger
  /// heights (null: tight for a pointer, a finger's height on a touch screen); comfortable is
  /// a finger's height everywhere.
  VisualDensity? get visual => this == compact ? null : VisualDensity.standard;
}

/// The signed-in person's choices for the density and view of tables.
abstract final class OoTablePreferences {
  static final missionsAsTable = ValueNotifier<bool>(false);

  /// Whether Runs are a table, not groups by what needs a person.
  static final runsAsTable = ValueNotifier<bool>(false);
  static final density = ValueNotifier<OoDensity>(OoDensity.comfortable);
  static Object? _owner;
  static void Function(Map<String, Object?>)? _save;

  static void bind(
    Object owner, {
    required OoDensity density,
    required bool missions,
    required bool runs,
    required void Function(Map<String, Object?>) save,
  }) {
    _owner = owner;
    _save = save;
    OoTablePreferences.density.value = density;
    missionsAsTable.value = missions;
    runsAsTable.value = runs;
  }

  static void release(Object owner) {
    if (!identical(_owner, owner)) return;
    _owner = null;
    _save = null;
    missionsAsTable.value = false;
    runsAsTable.value = false;
    density.value = OoDensity.comfortable;
  }

  static Future<void> chooseMissionsView({required bool table}) async {
    missionsAsTable.value = table;
    _save?.call({
      'appearance': {'missions_as_table': table},
    });
  }

  static Future<void> chooseRunsView({required bool table}) async {
    runsAsTable.value = table;
    _save?.call({
      'appearance': {'runs_as_table': table},
    });
  }

  static Future<void> choose(OoDensity chosen) async {
    density.value = chosen;
    _save?.call({
      'appearance': {'table_density': chosen.name},
    });
  }
}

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

  /// A row's cell; null (or an empty box or text) for a row with nothing in this column, which
  /// is then drawn with no label on a card.
  final Widget? Function(BuildContext context, T row) cell;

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
    return OoBadgeLine(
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
  final sort = route.sort ?? defaultSort?.$1;
  final column = columns.where((column) => column.id == sort).firstOrNull;
  final key = column?.sortKey;
  if (key == null) return shown;
  final ascending = route['order'] != null
      ? route['order'] == 'asc'
      : (route.sort != null || (defaultSort?.$2 ?? true));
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
    this.current,
    this.narrowed = false,
    this.cardBuilder,
    this.cardActions,
    this.beside = const [],
    this.address,
    this.brief,
    this.footer,
    super.key,
  });

  /// What a row is on a phone: a press opens it ([onOpen]), or unfolds its columns under it where
  /// a row opens nothing.
  final OoBrief Function(BuildContext context, T row)? brief;

  /// After the last row on a phone: a part of the page that is not what the person came for.
  final Widget? footer;

  /// The web address a row opens at, for a press with the middle button or with Ctrl (Cmd): the
  /// page opens it in another tab, inside the click. Null for a row that has none.
  final Uri? Function(T row)? address;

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

  /// The id of the row whose detail is open beside the table: marked apart from the checked rows.
  final String? current;

  @override
  State<OoDataTable<T>> createState() => _OoDataTableState<T>();
}

class _OoDataTableState<T> extends State<OoDataTable<T>> {
  final _search = TextEditingController();
  final _searchFocus = FocusNode();
  Timer? _debounce;
  final _selected = <String>{};
  final _hidden = <String>{};
  bool? _cards;

  /// The rows a phone shows with their columns under them.
  final _unfolded = <String>{};
  final _tools = GlobalKey<OoToolRowState>();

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

  /// `/` outside a text field and a terminal moves to the search.
  bool _slash(KeyEvent event) {
    if (event is! KeyDownEvent || !mounted) return false;
    if (event.logicalKey != LogicalKeyboardKey.slash) return false;
    final focused = FocusManager.instance.primaryFocus?.context;
    if (focused?.widget is EditableText ||
        focused?.findAncestorWidgetOfExactType<EditableText>() != null ||
        (focused != null && inTerminal(focused))) {
      return false;
    }
    if (ModalRoute.of(context)?.isCurrent == false) return false;
    if (_tools.currentState case final tools?) {
      tools.openSearch();
    } else {
      _searchFocus.requestFocus();
    }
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
    final current = route.sort ?? widget.defaultSort?.$1;
    final ascending = route['order'] != null
        ? route['order'] == 'asc'
        : (route.sort != null || (widget.defaultSort?.$2 ?? true));
    if (current != column.id) {
      _route(route.withField('sort', column.id).withField('order', 'asc'));
    } else if (ascending) {
      _route(route.withField('sort', column.id).withField('order', 'desc'));
    } else if (route.sort == null) {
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

  @override
  Widget build(BuildContext context) {
    if (widget.rows.isEmpty && widget.empty != null) return widget.empty!;
    final shown = _shown;
    final tokens = OoTokens.of(context);
    return LayoutBuilder(
      builder: (context, box) {
        final cards = _cards ?? box.maxWidth < widget.cardsBelow;
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (onPhone(context))
              _phoneTools(context, shown.length, cards)
            else ...[
              _toolbar(context, shown.length, cards),
              if (widget.presets.isNotEmpty) _presets(),
            ],
            if (_selected.isNotEmpty && widget.bulkActions.isNotEmpty)
              _bulkBar(tokens),
            Expanded(
              child: onPhone(context) && widget.footer != null
                  ? SingleChildScrollView(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          _table(context, shown, cards, scrolls: false),
                          Padding(
                            padding: const EdgeInsets.fromLTRB(
                              8,
                              8,
                              8,
                              ooUnderAction,
                            ),
                            child: widget.footer,
                          ),
                        ],
                      ),
                    )
                  : _table(context, shown, cards),
            ),
          ],
        );
      },
    );
  }

  /// The one row a phone has over the rows, with the page's own tools in it.
  Widget _phoneTools(BuildContext context, int count, bool cards) {
    final route = widget.route;
    final page = OoToolPage.toolsOf(context);
    final sort = route.sort;
    final total = widget.rows.length;
    final short = widget.narrowed || count == total
        ? '$count'
        : '$count of $total';
    final noun = total == 1 && widget.noun.endsWith('s')
        ? widget.noun.substring(0, widget.noun.length - 1)
        : widget.noun;
    final chips = [
      ...?page?.chips(),
      for (final facet in widget.facets)
        if (route.listOf(facet.id).isNotEmpty)
          _facetChip(facet, selected: true),
      if (sort != null)
        OoSetChip(
          key: const ValueKey('filter-sort'),
          label:
              'Sorted by ${widget.columns.where((column) => column.id == sort).firstOrNull?.label ?? sort}',
          onRemove: () =>
              _route(route.withField('sort', null).withField('order', null)),
        ),
    ];
    final filters = [
      for (final preset in widget.presets)
        MenuItemButton(
          key: ValueKey('preset-${preset.label}'),
          leadingIcon: Icon(
            preset.active(route) ? Icons.check : Icons.filter_alt_outlined,
          ),
          onPressed: () => _route(preset.apply(route)),
          child: Text(preset.label),
        ),
      for (final facet in widget.facets)
        SubmenuButton(
          menuChildren: _checklist(facet),
          child: Text(facet.label),
        ),
      ...addFilterEntries(
        route: route,
        onRoute: _route,
        choices: widget.fieldChoices,
      ),
    ];
    return OoToolRow(
      key: _tools,
      count: [?page?.countText, '$short $noun'].join(' · '),
      countKey: const ValueKey('table-count'),
      search: OoToolSearch(
        fieldKey: const ValueKey('table-search'),
        hint: 'Search ${widget.noun}',
        controller: _search,
        focusNode: _searchFocus,
        onChanged: _typed,
        onSubmitted: (_) => _applySearch(),
        onClear: () {
          _search.clear();
          _applySearch();
        },
      ),
      tools: [
        ...?page?.icons(context),
        if (filters.isNotEmpty)
          OoFilterMenu(
            compact: true,
            buttonKey: const ValueKey('add-filter'),
            menuChildren: filters,
          ),
        // A table sorts by its headers, and has columns to choose.
        if (!cards)
          _columnsMenu(density: true)
        else if (!widget.narrowed)
          _sortMenu(),
        _viewMode(cards),
        ...widget.leading,
        ?page?.refreshIcon,
      ],
      chips: [
        ...chips,
        if (chips.length > 1)
          TextButton(
            key: const ValueKey('clear-filters'),
            onPressed: () => _route(route.cleared),
            child: const Text('Clear filters'),
          ),
      ],
    );
  }

  Widget _viewMode(bool cards) => IconButton(
    key: const ValueKey('view-mode'),
    tooltip: cards ? 'Show as a table' : 'Show as cards',
    icon: Icon(cards ? Icons.table_rows_outlined : Icons.view_agenda),
    onPressed: () => setState(() => _cards = !cards),
  );

  /// Which columns a table shows, and with [density] how tall its rows are, where a phone has no
  /// room for a control of its own.
  Widget _columnsMenu({bool density = false}) => MenuAnchor(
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
      if (density)
        CheckboxMenuButton(
          value: OoTablePreferences.density.value == OoDensity.compact,
          onChanged: (on) => unawaited(
            OoTablePreferences.choose(
              on ?? false ? OoDensity.compact : OoDensity.comfortable,
            ),
          ),
          child: const Text('Compact rows'),
        ),
    ],
  );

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
      child: OoSearchField(
        fieldKey: const ValueKey('table-search'),
        controller: _search,
        focusNode: _searchFocus,
        onChanged: _typed,
        onSubmitted: (_) => _applySearch(),
        hint: 'Search ${widget.noun} (/)',
        onClear: () {
          _search.clear();
          _applySearch();
        },
      ),
    );
    final addFilter = idle.isNotEmpty || fields.isNotEmpty
        ? OoFilterMenu(
            buttonKey: const ValueKey('add-filter'),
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
                _viewMode(cards),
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
          InOnePiece(
            child: SegmentedChoice<OoDensity>(
              key: const ValueKey('density'),
              label: 'Row density',
              compact: true,
              options: const [
                SegmentOption(value: OoDensity.compact, label: 'Compact'),
                SegmentOption(
                  value: OoDensity.comfortable,
                  label: 'Comfortable',
                ),
              ],
              selected: density,
              onChanged: (chosen) =>
                  unawaited(OoTablePreferences.choose(chosen)),
            ),
          ),
          _viewMode(cards),
          _columnsMenu(),
        ],
      ),
    );
  }

  /// The sort a header gives on a table, as a menu for cards: each sortable column both ways.
  /// It writes the route's `sort` and `order` as the header does.
  Widget _sortMenu() {
    final route = widget.route;
    final sort = route.sort ?? widget.defaultSort?.$1;
    final ascending = route['order'] != null
        ? route['order'] == 'asc'
        : (route.sort != null || (widget.defaultSort?.$2 ?? true));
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

  /// The rows under their header, or as cards: caney's [ItemTable] draws them, keeps the
  /// keyboard's place by the row's id and builds what is in view. What a cell shows is ours.
  Widget _table(
    BuildContext context,
    List<T> shown,
    bool cards, {
    bool scrolls = true,
  }) {
    final phone = onPhone(context);
    final brief = phone && cards ? widget.brief : null;
    final route = widget.route;
    final sort = route.sort ?? widget.defaultSort?.$1;
    final ascending = route['order'] != null
        ? route['order'] == 'asc'
        : (route.sort != null || (widget.defaultSort?.$2 ?? true));
    final compact = OoTablePreferences.density.value == OoDensity.compact;
    final bulk = widget.bulkActions.isNotEmpty;
    final address = widget.address;
    return ItemTable<T>(
      rows: shown,
      current: widget.current,
      rowId: widget.rowId,
      rowName: widget.searchText,
      columns: [
        // A brief row has its actions with the rest, once it is unfolded.
        for (final (at, column) in _visible.indexed)
          if (brief == null || !column.actions)
            ItemColumn<T>(
              id: column.id,
              label: column.label,
              width: column.width,
              flex: column.flex,
              sortable: column.sortable,
              actions: column.actions,
              cell: (context, row) => _cell(
                context,
                column,
                row,
                detail: at == 0 && !cards && !compact,
              ),
            ),
        if (cards && brief == null && widget.cardActions != null)
          ItemColumn<T>(
            id: '-actions',
            label: '',
            actions: true,
            cell: (context, row) => widget.cardActions!(context, row),
          ),
      ],
      sort: sort == null ? null : (column: sort, ascending: ascending),
      onSort: (id) => _sort(widget.columns.firstWhere((each) => each.id == id)),
      onOpen:
          widget.onOpen ??
          (brief == null ? null : (row) => _unfold(widget.rowId(row))),
      below: brief == null
          ? null
          : (context, row) => _unfolded.contains(widget.rowId(row))
                ? _rest(context, row)
                : null,
      scrolls: scrolls,
      onOpenAside: address == null
          ? null
          : (row) {
              // Called by the click itself: openLink asks the launcher before anything is awaited.
              final Uri? url;
              try {
                url = address(row);
              } on FormatException {
                return; // an id the route refuses has no address
              }
              if (url != null) unawaited(openLink(context, url));
            },
      selected: bulk ? _selected : null,
      onSelected: bulk
          ? (ids) => setState(() {
              _selected
                ..clear()
                ..addAll(ids);
            })
          : null,
      card: brief == null
          ? widget.cardBuilder
          : (context, row) => _brief(context, row, brief(context, row)),
      cardsBelow: cards ? double.infinity : 0,
      padding: phone
          ? EdgeInsets.fromLTRB(8, 0, 8, scrolls ? ooUnderAction : 0)
          : const EdgeInsets.fromLTRB(16, 0, 16, 24),
      empty: Center(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Text(
            widget.route.filtered
                ? 'No ${widget.noun} match these filters.'
                : 'No ${widget.noun}.',
          ),
        ),
      ),
    );
  }

  void _unfold(String id) =>
      setState(() => _unfolded.remove(id) || _unfolded.add(id));

  Widget _brief(BuildContext context, T row, OoBrief brief) {
    final id = widget.rowId(row);
    final open = _unfolded.contains(id);
    return OoBriefLines(
      brief,
      trailing: OoUnfold(
        key: ValueKey('unfold-$id'),
        open: open,
        name: brief.name,
        onPressed: () => _unfold(id),
      ),
    );
  }

  /// Everything a brief row leaves out: each column under its name, then what can be done.
  Widget _rest(BuildContext context, T row) {
    final muted = Theme.of(context).textTheme.bodySmall
        ?.copyWith(color: OoTokens.of(context).muted);
    final actions = [
      for (final column in widget.columns)
        if (column.actions) ?_cell(context, column, row, detail: false),
      ?widget.cardActions?.call(context, row),
    ];
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 4, 12, 12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          for (final (at, column) in widget.columns.indexed)
            if (!column.actions)
              if (_cell(context, column, row, detail: at == 0)
                  case final cell?) ...[
                Padding(
                  padding: const EdgeInsets.only(top: 6),
                  child: ExcludeSemantics(
                    child: Text(column.label, style: muted),
                  ),
                ),
                Semantics(container: true, label: column.label, child: cell),
              ],
          if (actions.isNotEmpty)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Wrap(spacing: 8, runSpacing: 4, children: actions),
            ),
        ],
      ),
    );
  }

  /// A cell, null where it shows nothing; the first column's of a comfortable row has the
  /// [OoDataTable.detail] line under it.
  Widget? _cell(
    BuildContext context,
    OoColumn<T> column,
    T row, {
    required bool detail,
  }) {
    final cell = column.cell(context, row);
    final line = detail ? widget.detail : null;
    if (line == null) return cell == null || _isNothing(cell) ? null : cell;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ?cell,
        DefaultTextStyle.merge(
          style: TextStyle(color: OoTokens.of(context).muted),
          child: line(context, row),
        ),
      ],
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
