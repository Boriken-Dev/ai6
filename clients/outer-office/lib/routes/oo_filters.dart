import 'package:caney/shell.dart' show KeptAlive, ShellTab, TabStrip;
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
};

/// A field's value as a person reads it: an Operation by its name, anything else as it is.
String _valueWords(String field, String value) =>
    field == 'operation_id' ? OperationNames.of(value) : value;

/// Field [key] of [route] as a chip says it, such as `State: failed, blocked`.
String routeFieldLabel(OoRoute route, String key) =>
    '${key == 'tab' ? 'Tab' : _labels[key] ?? key}: '
    '${key == 'state' && route.states.isNotEmpty ? route.states.join(', ') : _valueWords(key, '${route[key]}')}';

/// Every filter of [route] as a removable chip, and "Clear filters"; nothing when the route
/// has none. The tab is not a filter.
class OoFilterBar extends StatelessWidget {
  const OoFilterBar({
    required this.route,
    required this.onRoute,
    this.padding = const EdgeInsets.fromLTRB(24, 0, 24, 8),
    this.only,
    super.key,
  });

  /// The fields to show, when a table shows the others itself.
  final List<String>? only;

  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;
  final EdgeInsetsGeometry padding;

  @override
  Widget build(BuildContext context) {
    if (!route.filtered) return const SizedBox.shrink();
    return Padding(
      padding: padding,
      child: Wrap(
        spacing: 8,
        runSpacing: 8,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          for (final key in route.keys)
            if (only?.contains(key) ?? (key != 'tab' && key != 'section'))
              InputChip(
                key: ValueKey('filter-$key'),
                label: Text(routeFieldLabel(route, key)),
                onDeleted: () => onRoute(route.without(key)),
                deleteButtonTooltipMessage: 'Remove this filter',
              ),
          TextButton(
            onPressed: () => onRoute(route.cleared),
            child: const Text('Clear filters'),
          ),
        ],
      ),
    );
  }
}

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
  Widget build(BuildContext context) => PopupMenuButton<(String?, String?)>(
    tooltip: 'Sort',
    icon: const Icon(Icons.sort),
    onSelected: (choice) => onRoute(
      route.withField('sort', choice.$1).withField('order', choice.$2),
    ),
    itemBuilder: (context) => [
      PopupMenuItem(value: (null, null), child: Text(defaultLabel)),
      for (final sort in routeWords(route.page, 'sort')) ...[
        PopupMenuItem(
          value: (sort, 'asc'),
          child: Text('${_labels[sort] ?? sort}, ascending'),
        ),
        PopupMenuItem(
          value: (sort, 'desc'),
          child: Text('${_labels[sort] ?? sort}, descending'),
        ),
      ],
    ],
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

/// The fields of [choices] the page can still narrow by (the route holds no value for them, and the
/// shown rows hold some), each as a menu entry listing its values; choosing one writes it to the
/// route. Empty when there is nothing to offer. The one "Add filter" menu of a page is made of
/// these, whether it is [OoAddFilter] or a table's own (`OoDataTable.fieldChoices`).
List<Widget> addFilterEntries({
  required OoRoute route,
  required ValueChanged<OoRoute> onRoute,
  required List<OoFilterChoice> choices,
}) => [
  for (final choice in choices)
    if (route[choice.field] == null && choice.values.isNotEmpty)
      SubmenuButton(
        menuChildren: [
          for (final value in ({...choice.values}.toList()..sort()))
            MenuItemButton(
              onPressed: () => onRoute(route.withField(choice.field, value)),
              child: Text(_valueWords(choice.field, value)),
            ),
        ],
        child: Text(_labels[choice.field] ?? choice.field),
      ),
];

/// "Add filter": each field the page can narrow by and is not narrowed by yet, with the values
/// the shown rows hold; choosing one writes it to the route, where [OoFilterBar] shows it as a
/// chip. Nothing when there is nothing to offer.
class OoAddFilter extends StatelessWidget {
  const OoAddFilter({
    required this.route,
    required this.onRoute,
    required this.choices,
    this.compact = false,
    super.key,
  });

  /// Only its icon, for a phone.
  final bool compact;

  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;
  final List<OoFilterChoice> choices;

  @override
  Widget build(BuildContext context) {
    final entries = addFilterEntries(
      route: route,
      onRoute: onRoute,
      choices: choices,
    );
    if (entries.isEmpty) return const SizedBox.shrink();
    return OoFilterMenu(compact: compact, menuChildren: entries);
  }
}

/// The button of the "Add filter" menu, or its icon alone where it is [compact].
class OoFilterMenu extends StatelessWidget {
  const OoFilterMenu({
    required this.menuChildren,
    this.compact = false,
    this.buttonKey,
    super.key,
  });

  final List<Widget> menuChildren;
  final bool compact;
  final Key? buttonKey;

  @override
  Widget build(BuildContext context) => MenuAnchor(
    menuChildren: menuChildren,
    builder: (context, controller, _) {
      void press() =>
          controller.isOpen ? controller.close() : controller.open();
      return compact
          ? IconButton(
              key: buttonKey,
              tooltip: 'Add filter',
              onPressed: press,
              icon: const Icon(Icons.filter_list),
            )
          : TextButton.icon(
              key: buttonKey,
              onPressed: press,
              icon: const Icon(Icons.filter_list),
              label: const Text('Add filter'),
            );
    },
  );
}
