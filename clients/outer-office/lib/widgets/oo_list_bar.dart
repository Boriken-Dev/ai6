import 'dart:async';

import 'package:caney/shell.dart';
import 'package:material_ui/material_ui.dart';

import '../routes/oo_filters.dart'
    show OoFilterChoice, routeFieldName, routeValueWords;
import '../routes/oo_route.dart';
import '../shell/operation_names.dart';
import '../shell/oo_search.dart' show OoSearchWords;
import 'oo_phone.dart' show onPhone;

/// The fields of a route that are no filter.
const _notFilters = {'tab', 'section', 'text', 'sort', 'order'};

/// [noun] after [count], such as `1 Agent`.
String ooCounted(int count, String noun) =>
    '$count ${count == 1 && noun.endsWith('s') ? noun.substring(0, noun.length - 1) : noun}';

/// The facets of the fields a page narrows by itself: [choices], each with a value for every row
/// that holds it, and what the [route] holds. A field with neither is left out.
List<TableFacet> ooChoiceFacets(OoRoute route, List<OoFilterChoice> choices) {
  final facets = <TableFacet>[];
  for (final (:field, values: held) in choices) {
    final counts = <String, int>{
      for (final value in route.listOf(field)) value: 0,
    };
    for (final value in held) {
      counts[value] = (counts[value] ?? 0) + 1;
    }
    if (counts.isEmpty) continue;
    final values = [
      for (final MapEntry(key: value, value: count) in counts.entries)
        TableFacetValue(
          value,
          label: routeValueWords(field, value),
          count: count,
        ),
    ]..sort((a, b) => a.label.toLowerCase().compareTo(b.label.toLowerCase()));
    facets.add(TableFacet(field, label: routeFieldName(field), values: values));
  }
  return facets;
}

/// The one Operation a page shows, as a phone's bar says it; a wide window's picker does.
String ooOperationSaid(BuildContext context, String? id) =>
    id == null || !onPhone(context) ? '' : OperationNames.of(id);

/// The sentence that explains a list: a button among a phone's tools.
List<Widget> ooAboutTool(BuildContext context, String about, String text) => [
  if (onPhone(context)) HintButton(about: about, text: text),
];

/// The same sentence under the bar of a wide window.
List<Widget> ooAboutNote(BuildContext context, String text) => [
  if (!onPhone(context))
    Padding(
      padding: const EdgeInsets.fromLTRB(24, 0, 24, 4),
      child: Text(text, style: Theme.of(context).textTheme.titleMedium),
    ),
];

/// The row over a list: caney's [TableFilterBar], where the search, what is chosen of [facets]
/// and every other field set are the [route]'s. Without a [route] it holds only [count] and
/// [tools].
class OoListBar<T> extends StatefulWidget {
  const OoListBar({
    this.route,
    this.onRoute,
    this.count = '',
    this.facets = const [],
    this.searchable = true,
    this.hidden = const [],
    this.selection,
    this.columns = const [],
    this.sort,
    this.onSort,
    this.tools = const [],
    this.searchFocus,
    this.folded,
    super.key,
  });

  final OoRoute? route;
  final ValueChanged<OoRoute>? onRoute;

  /// How many there are, as the list says it; nothing when empty.
  final String count;

  /// The fields a person picks values of. A facet's ID is the route's field.
  final List<TableFacet> facets;
  final bool searchable;

  /// Fields of the route the page shows by itself, which get no chip.
  final List<String> hidden;

  final TableSelection<T>? selection;
  final List<ItemColumn<T>> columns;
  final ItemSort? sort;
  final ValueChanged<String>? onSort;
  final List<Widget> tools;
  final FocusNode? searchFocus;
  final bool? folded;

  @override
  State<OoListBar<T>> createState() => _OoListBarState<T>();
}

class _OoListBarState<T> extends State<OoListBar<T>> {
  /// The search as typed, which the route holds trimmed and a moment later.
  String? _typed;
  Timer? _later;

  @override
  void didUpdateWidget(OoListBar<T> oldWidget) {
    super.didUpdateWidget(oldWidget);
    final text = widget.route?['text'] ?? '';
    if (text != (oldWidget.route?['text'] ?? '') && _typed?.trim() != text) {
      _later?.cancel();
      _typed = null;
    }
  }

  @override
  void dispose() {
    _later?.cancel();
    super.dispose();
  }

  Uri _addressOf(OoRoute route) => Uri.parse(route.location);

  /// The fields this bar narrows by: its facets, and whatever else the route holds as a filter.
  Set<String> get _fields => {
    for (final facet in widget.facets) facet.id,
    for (final key in widget.route!.keys)
      if (!_notFilters.contains(key) && !widget.hidden.contains(key)) key,
  };

  TableFilters get _filters {
    final route = widget.route;
    if (route == null) return const TableFilters.empty();
    final filters = TableFilters.fromAddress(
      _addressOf(route),
      facets: _fields,
    );
    final typed = _typed;
    return typed == null ? filters : filters.withQuery(typed);
  }

  void _go(OoRoute route) {
    if (route != widget.route) widget.onRoute!(route);
  }

  /// Writes [next] into the route. A search the route refuses (too long) leaves the one there.
  void _write(TableFilters next) {
    final held = widget.route!;
    var route = held;
    // `without` also drops what needs the field, such as the Mission of an Operation.
    for (final id in _fields) {
      if (!next.chosen.containsKey(id)) route = route.without(id);
    }
    final address = _addressOf(route);
    final fields = _fields.where(
      (id) => !held.keys.contains(id) || route.keys.contains(id),
    );
    OoRoute saying(String query) => OoRoute.fromLocation(
      next
          .withQuery(query)
          .inAddress(
            address,
            facets: fields,
            sort: TableFilters.sortFrom(address),
          ),
    );
    try {
      _go(saying(next.query));
    } on FormatException {
      _go(saying(held['text'] ?? ''));
    }
  }

  void _changed(TableFilters next) {
    final now = _filters;
    _later?.cancel();
    // "Clear filters" empties several at once.
    if (next.activeCount == 0 && now.activeCount > 1) {
      setState(() => _typed = null);
      _go(widget.route!.cleared);
      return;
    }
    if (next.query != now.query) {
      setState(() => _typed = next.query);
      if (next.query.isNotEmpty) {
        _later = Timer(
          const Duration(milliseconds: 400),
          () => _write(_filters),
        );
        return;
      }
    }
    _write(next);
  }

  @override
  Widget build(BuildContext context) {
    final filters = _filters;
    final searchable = widget.searchable && widget.route != null;
    // No row for a bar with nothing in it.
    if (!searchable &&
        widget.facets.isEmpty &&
        widget.tools.isEmpty &&
        widget.count.isEmpty &&
        filters.activeCount == 0) {
      return const SizedBox.shrink();
    }
    // Only the count is the list's own; the bar's other words are the app's.
    return ShellWordsScope(
      words: OoSearchWords.counting(widget.count),
      child: TableFilterBar<T>(
        filters: filters,
        onChanged: _changed,
        // The count's words are [count]'s.
        shown: 0,
        total: 0,
        facets: widget.facets,
        searchable: searchable,
        searchFocus: widget.searchFocus,
        folded: widget.folded,
        selection: widget.selection,
        columns: widget.columns,
        sort: widget.sort,
        onSort: widget.onSort,
        tools: widget.tools,
      ),
    );
  }
}
