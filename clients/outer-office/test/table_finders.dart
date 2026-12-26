import 'package:caney/shell.dart' show ItemTable;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

final _table = find.byWidgetPredicate((widget) => widget is ItemTable);

/// caney's row of a list of rows: a private widget keyed by the row's id.
bool _isRow(Widget widget) => widget.runtimeType.toString() == '_IdRow';

/// What a test finds in the table of [OoDataTable], which caney's [ItemTable] draws: a row, or a
/// card, is caney's row keyed by the row's id.
Finder rowOf(String id) => find.descendant(
  of: _table,
  matching: find.byWidgetPredicate(
    (widget) => _isRow(widget) && widget.key == ValueKey<String>(id),
  ),
);

/// The ids of the rows that are built, top to bottom.
List<String> listedRows(WidgetTester tester) => [
  for (final widget in tester.widgetList<Widget>(
    find.descendant(
      of: _table,
      matching: find.byWidgetPredicate(
        (widget) => _isRow(widget) && widget.key is ValueKey<String>,
      ),
    ),
  ))
    (widget.key! as ValueKey<String>).value,
];

/// The header of the column [label], in the table.
Finder headerOf(String label) =>
    find.descendant(of: _table, matching: find.text(label));

/// The checkbox in the header for all the rows shown (the first one in the table).
Finder selectAllBox() =>
    find.descendant(of: _table, matching: find.byType(Checkbox)).first;
