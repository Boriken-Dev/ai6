import 'package:caney/shell.dart'
    show KeptAlive, ShellMenuItem, ShellTab, TabStrip, ToolMenu;
import 'package:material_ui/material_ui.dart';

import '../shell/operation_names.dart';
import 'oo_route.dart';

/// How a route field is named on a filter chip.
const _labels = {
  'operation_id': 'Operation',
  'state': 'State',
  'station_id': 'Station',
  'agent': 'Agent',
  'text': 'Text',
  'sort': 'Sorted by',
  'order': 'Order',
  'mission_id': 'Mission',
  'run_id': 'Run',
  'theater_id': 'Theater',
  'role': 'Role',
  'request_id': 'Request',
  'item_id': 'Item',
  'kind': 'Kind',
  'key': 'Record',
  'pool': 'Pool',
  'subtree': 'Subtree',
  'compartment': 'Compartment',
  'handler': 'Handler',
  'event': 'Event',
  'actor': 'Actor',
  'action': 'Action',
  'subject': 'Subject',
  'reviews': 'Reviewer turns',
  'report_id': 'Report',
  'operation': 'Operation',
  'origin': 'Filed by',
  'classification': 'Classification',
  'report_kind': 'Kind',
  'priority': 'Priority',
  'sleeper': 'Sleeper',
};

/// A field's value as a person reads it: an Operation by its name, anything else as it is.
String _valueWords(String field, String value) =>
    field == 'operation_id' ? OperationNames.of(value) : value;

/// The name of route field [field]; a name that is no field stays as it is.
String routeFieldName(String field) => _labels[field] ?? field;

/// A field's value as a person reads it.
String routeValueWords(String field, String value) => _valueWords(field, value);

/// The doors a Missions route asks by, whose chips name the door and not the field.
const routeDoors = {
  ('mine', 'true'): 'Mine',
  ('via', 'moneypenny'): 'Queued by Moneypenny',
  ('via', 'assistant'): 'Queued by an assistant',
};

/// A chosen value as its chip says it. [field] is a route field, or already its label.
String routeChipWords(String field, String value) =>
    routeDoors[(field, value)] ??
    '${routeFieldName(field)}: ${_valueWords(field, value)}';

/// Field [key] of [route] as a chip says it, such as `State: failed, blocked`.
String routeFieldLabel(OoRoute route, String key) =>
    '${key == 'tab' ? 'Tab' : _labels[key] ?? key}: '
    '${key == 'state' && route.states.isNotEmpty ? route.states.join(', ') : _valueWords(key, '${route[key]}')}';

/// The sort and order of a Missions or Runs route, as a menu.
class OoSortMenu extends StatelessWidget {
  const OoSortMenu({
    required this.route,
    required this.onRoute,
    this.defaultLabel = 'Board order',
    super.key,
  });

  /// What the route without a sort is called in the menu.
  final String defaultLabel;

  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;

  static const _labels = {
    'updated': 'Last updated',
    'created': 'First seen',
    'state': 'State',
    'operation': 'Operation',
    'mission': 'Mission',
    'run': 'Run',
    'priority': 'Priority',
    'title': 'Title',
    'source': 'Source',
  };

  @override
  Widget build(BuildContext context) => ToolMenu(
    icon: Icons.sort,
    tooltip: 'Sort',
    items: () => [
      _item(defaultLabel, null, null),
      for (final sort in routeWords(route.page, 'sort'))
        for (final order in const ['asc', 'desc'])
          _item(
            '${_labels[sort] ?? sort}, '
            '${order == 'asc' ? 'ascending' : 'descending'}',
            sort,
            order,
          ),
    ],
  );

  ShellMenuItem _item(String label, String? sort, String? order) =>
      ShellMenuItem(
        label: label,
        checked:
            route.sort == sort && (sort == null || route['order'] == order),
        onPressed: () =>
            onRoute(route.withField('sort', sort).withField('order', order)),
      );
}

/// A page made of [tabs], each an id, a label and its body, showing the tab whose id is
/// [selected] (the first when it is `null` or not among them) and telling [onSelect] when
/// the person picks another. One tab is shown without a strip; none says [empty].
///
/// The strip is caney's [TabStrip] (sized by the person's density, never scrolling: what does
/// not fit goes to a menu at its end, and Left, Right, Home and End move along it). With [keep]
/// a tab's body is built when first shown and stays built while another is shown, as a live
/// terminal needs; otherwise only the shown one is built.
class OoTabs extends StatefulWidget {
  const OoTabs({
    required this.tabs,
    required this.empty,
    this.selected,
    this.onSelect,
    this.keep = false,
    this.label = 'Tabs',
    super.key,
  });

  final List<(String, String, Widget)> tabs;
  final String empty;
  final String? selected;
  final ValueChanged<String>? onSelect;
  final bool keep;

  /// What a screen reader calls the strip.
  final String label;

  @override
  State<OoTabs> createState() => _OoTabsState();
}

class _OoTabsState extends State<OoTabs> {
  /// What the person picked, while the page does not hold the choice itself.
  String? _picked;

  String get _shown {
    // A page that hears the pick holds the choice (its route does); null there is the first.
    final wanted = widget.onSelect == null
        ? widget.selected ?? _picked
        : widget.selected;
    return widget.tabs.any((tab) => tab.$1 == wanted)
        ? wanted!
        : widget.tabs.first.$1;
  }

  void _pick(String id) {
    if (id == _shown) return;
    setState(() => _picked = id);
    widget.onSelect?.call(id);
  }

  @override
  Widget build(BuildContext context) {
    final tabs = widget.tabs;
    if (tabs.isEmpty) return Center(child: Text(widget.empty));
    if (tabs.length < 2) return tabs.single.$3;
    final shown = _shown;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        TabStrip(
          label: widget.label,
          tabs: [
            for (final (id, label, _) in tabs)
              ShellTab(id: id, label: label, closable: false),
          ],
          selected: shown,
          onSelect: _pick,
        ),
        // The strip draws no line under itself.
        const Divider(height: 1),
        Expanded(
          child: widget.keep
              ? Stack(
                  fit: StackFit.expand,
                  children: [
                    for (final (id, _, body) in tabs)
                      KeptAlive(
                        key: ValueKey(id),
                        shown: id == shown,
                        child: body,
                      ),
                  ],
                )
              : KeyedSubtree(
                  key: ValueKey(shown),
                  child: tabs.firstWhere((tab) => tab.$1 == shown).$3,
                ),
        ),
      ],
    );
  }
}

/// One field a page can narrow by, with the values its rows hold.
typedef OoFilterChoice = ({String field, List<String> values});
