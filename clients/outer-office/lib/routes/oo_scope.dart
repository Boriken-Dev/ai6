import 'package:caney/shell.dart' show ToolButton;
import 'package:material_ui/material_ui.dart';

import '../main.dart' show ReadForbidden;
import '../shell/oo_link.dart';
import '../shell/oo_shell.dart' show OoBreakpoints;
import '../shell/operation_names.dart';
import '../theme/oo_icon.dart';
import 'oo_route.dart';

/// The picker's value for every Operation the person may read: a route without
/// `operation_id`.
const allOperations = '\u0000all';

/// Which Operations a page reads, from its route: the one `operation_id` names when the person
/// may read it, every one they may when it names none, none when it names one they may not.
class OoScope {
  OoScope(this.route, this.readable);

  final OoRoute route;

  /// The Operations the person may read for this page.
  final List<String> readable;

  /// The one Operation named and readable; `null` for All or an unreadable one.
  String? get operation {
    final named = route['operation_id'];
    return named != null && readable.contains(named) ? named : null;
  }

  /// Whether the route names an Operation the person may not read.
  bool get unreadable => route['operation_id'] != null && operation == null;

  /// Whether every readable Operation is shown.
  bool get all => route['operation_id'] == null;

  /// The Operations to read.
  List<String> get shown => switch (operation) {
    final String operation => [operation],
    null when unreadable => const [],
    null => readable,
  };
}

/// Reads [load] for every Operation of [operations] at once. Rows come back with the Operation
/// they were read in; an Operation whose read fails keeps its rows from [previous] and is named
/// in `failed` with the reason. Among several Operations, one the account may not read
/// (`ReadForbidden`) is left out without a word.
Future<({List<(String, T)> rows, Map<String, String> failed})> readEach<T>(
  List<String> operations,
  Future<List<T>> Function(String operation) load,
  List<(String, T)> previous,
) async {
  final reads = await Future.wait([
    for (final operation in operations)
      load(operation).then<(String, List<T>?, String?)>(
        (rows) => (operation, rows, null),
        onError: (Object error) => (
          operation,
          null,
          error is ReadForbidden && operations.length > 1
              ? null
              : error is StateError
              ? error.message
              : '$error',
        ),
      ),
  ]);
  return (
    rows: [
      for (final (operation, rows, _) in reads)
        ...(rows ??
                [
                  for (final (from, row) in previous)
                    if (from == operation) row,
                ])
            .map((row) => (operation, row)),
    ],
    failed: {for (final (operation, _, error) in reads) operation: ?error},
  );
}

/// The Operation picker of a page that reads Operations, as a tool of its list's bar: "All
/// Operations" first, the default, then each Operation. A choice drops the route's [narrower]
/// fields, which belong to one Operation. A wide window says which is shown; a phone has its
/// icon.
class OoOperationPicker extends StatelessWidget {
  const OoOperationPicker({
    required this.scope,
    required this.onRoute,
    this.narrower = const [],
    super.key,
  });

  final OoScope scope;
  final ValueChanged<OoRoute> onRoute;
  final List<String> narrower;

  @override
  Widget build(BuildContext context) => _OperationMenu(
    shown: scope.all ? allOperations : scope.operation,
    values: [
      (allOperations, 'All Operations'),
      for (final id in scope.readable) (id, OperationNames.of(id)),
    ],
    pick: _choose,
  );

  void _choose(String chosen) {
    final all = chosen == allOperations;
    if (all ? scope.all : chosen == scope.operation) return;
    var route = scope.route;
    for (final field in narrower) {
      route = route.without(field);
    }
    onRoute(
      all
          ? route.without('operation_id')
          : route.withField('operation_id', chosen),
    );
  }
}

/// The picker as a tool of [scope]'s page, where there is something to choose.
List<Widget> ooScopeTools(
  OoScope scope,
  ValueChanged<OoRoute> onRoute, [
  List<String> narrower = const [],
]) => [
  if (scope.readable.length > 1 || scope.unreadable)
    OoOperationPicker(scope: scope, onRoute: onRoute, narrower: narrower),
];

/// The picker of a page that shows one Operation at a time.
class OoOneOperation extends StatelessWidget {
  const OoOneOperation({
    required this.all,
    required this.shown,
    required this.pick,
    super.key,
  });

  final List<String> all;
  final String? shown;
  final ValueChanged<String> pick;

  @override
  Widget build(BuildContext context) => _OperationMenu(
    shown: shown,
    values: [for (final id in all) (id, OperationNames.of(id))],
    pick: pick,
  );
}

/// A menu behind an icon on a phone, a dropdown that says the choice on a wide window.
class _OperationMenu extends StatelessWidget {
  const _OperationMenu({
    required this.shown,
    required this.values,
    required this.pick,
  });

  final String? shown;
  final List<(String, String)> values;
  final ValueChanged<String> pick;

  @override
  Widget build(BuildContext context) {
    if (MediaQuery.sizeOf(context).width >= OoBreakpoints.phone) {
      return DropdownButton<String>(
        // No higher than the bar's row.
        isDense: true,
        value: values.any((each) => each.$1 == shown) ? shown : null,
        hint: const Text('Operation'),
        items: [
          for (final (value, label) in values)
            DropdownMenuItem(value: value, child: Text(label)),
        ],
        onChanged: (chosen) {
          if (chosen != null) pick(chosen);
        },
      );
    }
    final side = ToolButton.sizeOf(context);
    return PopupMenuButton<String>(
      tooltip: 'Operation',
      // As large as the tools beside it.
      style: IconButton.styleFrom(
        fixedSize: Size.square(side),
        minimumSize: Size.square(side),
        padding: EdgeInsets.zero,
        iconSize: ToolButton.iconSizeOf(context),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
      ),
      icon: const OoIcon(OoIconName.operations),
      onSelected: pick,
      itemBuilder: (context) => [
        for (final (value, label) in values)
          CheckedPopupMenuItem(
            value: value,
            checked: value == shown,
            child: Text(label),
          ),
      ],
    );
  }
}

/// The heading of one Operation's rows on a page showing All.
class OoOperationHeading extends StatelessWidget {
  const OoOperationHeading(this.operation, {super.key});

  final String operation;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(8, 16, 8, 4),
    child: OoLinkLine([
      (
        'Operation ${OperationNames.of(operation)}',
        OoLinkTo.operation(operation),
      ),
    ], style: Theme.of(context).textTheme.titleSmall),
  );
}

/// What failed to read, one line per Operation when several are shown.
class OoReadFailures extends StatelessWidget {
  const OoReadFailures({
    required this.failed,
    required this.several,
    super.key,
  });

  final Map<String, String> failed;
  final bool several;

  @override
  Widget build(BuildContext context) => Padding(
    padding: EdgeInsets.symmetric(
      horizontal: MediaQuery.sizeOf(context).width < OoBreakpoints.phone
          ? 12
          : 24,
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        for (final MapEntry(key: operation, value: why) in failed.entries)
          Text(
            several ? 'Operation ${OperationNames.of(operation)}: $why' : why,
          ),
      ],
    ),
  );
}
