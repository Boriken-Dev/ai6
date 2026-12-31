import 'dart:async';

import 'package:caney/shell.dart';
import 'package:flutter/foundation.dart' show listEquals;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../assistant/pages.dart' show openLink;
import '../routes/oo_filters.dart' show OoFilterChoice;
import '../routes/oo_route.dart';
import '../shell/oo_shell.dart' show OoBreakpoints;
import '../theme/oo_tokens.dart';
import '../theme/oo_theme.dart' show OoOverPage;
import 'in_one_piece.dart';
import 'in_terminal.dart';
import 'oo_list_bar.dart';
import 'oo_phone.dart';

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
    return BadgeRow(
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
    this.tools = const [],
    this.lead,
    this.hidden = const [],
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
  final ItemBrief Function(BuildContext context, T row)? brief;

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
  /// [rows]), with a value for each row that holds it; offered beside the [facets].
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

  /// The page's own tools, first in the bar's row: `ToolButton`s and `ToolMenu`s.
  final List<Widget> tools;

  /// Said before the count, such as the one Operation the rows are of.
  final String? lead;

  /// Fields of the route the page shows by itself, which get no chip.
  final List<String> hidden;

  /// The id of the row whose detail is open beside the table: marked apart from the checked rows.
  final String? current;

  @override
  State<OoDataTable<T>> createState() => _OoDataTableState<T>();
}

class _OoDataTableState<T> extends State<OoDataTable<T>> {
  final _searchFocus = FocusNode(debugLabel: 'table search');
  final _selected = <String>{};
  final _hidden = <String>{};
  bool? _cards;

  @override
  void initState() {
    super.initState();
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
    _searchFocus.dispose();
    super.dispose();
  }

  @override
  void didUpdateWidget(OoDataTable<T> oldWidget) {
    super.didUpdateWidget(oldWidget);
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
  List<TableFacet>? _counted;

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
    _counted = null;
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

  void _sortBy(String id) =>
      _sort(widget.columns.firstWhere((each) => each.id == id));

  @override
  Widget build(BuildContext context) {
    if (widget.rows.isEmpty && widget.empty != null) return widget.empty!;
    final shown = _shown;
    final phone = onPhone(context);
    return LayoutBuilder(
      builder: (context, box) {
        final cards = _cards ?? box.maxWidth < widget.cardsBelow;
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _bar(
              context,
              shown,
              cards,
              // The bar's tools do not wrap: the choice is too wide beside them on less.
              densityShown: !cards && box.maxWidth >= 1200,
            ),
            if (!phone && widget.presets.isNotEmpty) _presets(),
            Expanded(
              child: phone && widget.footer != null
                  ? SingleChildScrollView(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          _table(context, shown, cards, scrolls: false),
                          Padding(
                            padding: EdgeInsets.fromLTRB(
                              8,
                              8,
                              8,
                              8 + PageAction.roomUnderOf(context),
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

  /// The one row over the rows: the search, what narrows them, the page's tools and the table's.
  Widget _bar(
    BuildContext context,
    List<T> shown,
    bool cards, {
    required bool densityShown,
  }) {
    final total = widget.rows.length;
    final counted = widget.narrowed || shown.length == total
        ? ooCounted(shown.length, widget.noun)
        : '${shown.length} of ${ooCounted(total, widget.noun)}';
    final sort = widget.route.sort ?? widget.defaultSort?.$1;
    final ascending = widget.route['order'] != null
        ? widget.route['order'] == 'asc'
        : (widget.route.sort != null || (widget.defaultSort?.$2 ?? true));
    // Cards have no header to sort by; a page that sorts itself has a menu of its own.
    final sorts = cards && !widget.narrowed;
    return OoListBar<T>(
      route: widget.route,
      onRoute: _route,
      count: [?widget.lead, counted].join(' · '),
      facets: [
        ..._facets(),
        ...ooChoiceFacets(widget.route, widget.fieldChoices),
      ],
      hidden: widget.hidden,
      searchFocus: _searchFocus,
      folded: cards ? true : null,
      selection: widget.bulkActions.isEmpty ? null : _selection(shown),
      columns: sorts
          ? [
              for (final column in widget.columns)
                ItemColumn<T>(
                  id: column.id,
                  label: column.label,
                  sortable: column.sortable,
                  cell: (_, _) => null,
                ),
            ]
          : const [],
      sort: sort == null ? null : (column: sort, ascending: ascending),
      onSort: sorts ? _sortBy : null,
      tools: [
        ...widget.tools,
        if (densityShown) _density(),
        if (!cards) _columnsMenu(density: !densityShown),
        if (onPhone(context) && widget.presets.isNotEmpty) _presetMenu(),
        ToolButton(
          key: const ValueKey('view-mode'),
          icon: cards ? Icons.table_rows_outlined : Icons.view_agenda,
          tooltip: cards ? 'Show as a table' : 'Show as cards',
          onPressed: () => setState(() => _cards = !cards),
        ),
      ],
    );
  }

  /// The facets, each value with how many rows would hold it.
  List<TableFacet> _facets() {
    if (widget.facets.isEmpty) return const [];
    if (!widget.narrowed) {
      if (_counted case final counted?) return counted;
    }
    final route = widget.route;
    final facets = {for (final facet in widget.facets) facet.id: facet};
    final counted =
        TableFilters(
          query: route['text'] ?? '',
          chosen: {for (final id in facets.keys) id: route.listOf(id).toSet()},
        ).apply<T>(
          widget.rows,
          searchText: widget.searchText,
          facets: [
            for (final facet in widget.facets)
              TableFacet(
                facet.id,
                label: facet.label,
                multiple: true,
                values: [
                  for (final value in _options(facet))
                    TableFacetValue(value, label: facet.labelOf(value)),
                ],
              ),
          ],
          valuesOf: (row, id) => facets[id]!.values(row),
        );
    return _counted = counted.facets;
  }

  TableSelection<T> _selection(List<T> shown) => TableSelection<T>(
    rows: shown,
    rowId: widget.rowId,
    selected: _selected,
    onClear: () => setState(_selected.clear),
    actions: [
      for (final action in widget.bulkActions)
        TableAction<T>(
          action.label,
          enabled: action.enabled,
          onPressed: (rows) async {
            await action.onSelected(rows);
            if (mounted) setState(_selected.clear);
          },
        ),
    ],
  );

  /// How tall the rows are; where the bar has no room for it, the Columns menu holds it.
  Widget _density() => ConstrainedBox(
    constraints: const BoxConstraints(maxWidth: 400),
    child: InOnePiece(
      child: SegmentedChoice<OoDensity>(
        key: const ValueKey('density'),
        label: 'Row density',
        compact: true,
        options: const [
          SegmentOption(value: OoDensity.compact, label: 'Compact'),
          SegmentOption(value: OoDensity.comfortable, label: 'Comfortable'),
        ],
        selected: OoTablePreferences.density.value,
        onChanged: (chosen) => unawaited(OoTablePreferences.choose(chosen)),
      ),
    ),
  );

  /// Which columns a table shows, and with [density] how tall its rows are.
  Widget _columnsMenu({required bool density}) => MenuAnchor(
    builder: (context, controller, _) => ToolButton(
      key: const ValueKey('columns'),
      icon: Icons.view_column_outlined,
      tooltip: 'Columns',
      onPressed: () =>
          controller.isOpen ? controller.close() : controller.open(),
    ),
    menuChildren: [
      const OoOverPage(),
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

  Widget _presetMenu() => ToolMenu(
    key: const ValueKey('presets'),
    icon: Icons.bookmarks_outlined,
    tooltip: 'Views',
    items: () => [
      for (final preset in widget.presets)
        ShellMenuItem(
          label: preset.label,
          checked: preset.active(widget.route),
          onPressed: () => _route(preset.apply(widget.route)),
        ),
    ],
  );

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
      // A brief row is named by its brief.
      rowName: brief == null ? widget.searchText : null,
      columns: [
        // An unfolded brief row leaves out its first column, taking it for the name. Ours can hold
        // what the brief does not, such as the link to the row's page.
        if (brief != null)
          ItemColumn<T>(id: '-brief', label: '', cell: (_, _) => null),
        for (final (at, column) in _visible.indexed)
          ItemColumn<T>(
            id: column.id,
            label: column.label,
            width: column.width,
            flex: column.flex,
            sortable: column.sortable,
            actions: column.actions,
            cell: (context, row) {
              final cell = _cell(
                context,
                column,
                row,
                detail: at == 0 && !cards && !compact,
              );
              // A name alone is already said above.
              return brief != null &&
                      cell is Text &&
                      cell.data == brief(context, row).name
                  ? null
                  : cell;
            },
          ),
        if (cards && widget.cardActions != null)
          ItemColumn<T>(
            id: '-actions',
            label: '',
            actions: true,
            cell: (context, row) => widget.cardActions!(context, row),
          ),
      ],
      sort: sort == null ? null : (column: sort, ascending: ascending),
      onSort: _sortBy,
      onOpen: widget.onOpen,
      brief: brief == null ? null : (row) => brief(context, row),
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
      card: brief == null ? widget.cardBuilder : null,
      cardsBelow: cards ? double.infinity : 0,
      // The table keeps by itself the room the page's action floats over.
      padding: phone
          ? EdgeInsets.fromLTRB(8, 0, 8, scrolls ? 8 : 0)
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

/// Whether a cell shows nothing: an empty box or an empty text.
bool _isNothing(Widget cell) => switch (cell) {
  SizedBox(child: null, :final width, :final height) =>
    (width ?? 0) == 0 && (height ?? 0) == 0,
  Text(data: final text?, textSpan: null) => text.trim().isEmpty,
  _ => false,
};
