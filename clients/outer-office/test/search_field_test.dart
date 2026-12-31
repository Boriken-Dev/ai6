import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'routes_test.dart' show browserBackTo;
import 'search_level.dart';
import 'shell_test.dart' show demoAt;

import 'package:caney/shell.dart' show SearchField, TableFilterBar;

/// Each page with a search field: where it is, and the panel's name where it has two.
const _fields = [
  ('/overview', 'Operations'),
  ('/overview', 'Stations'),
  ('/audit', null),
  ('/runs', null),
];

void main() {
  for (final width in [1400.0, 420.0]) {
    for (final scale in [1.0, 1.3]) {
      for (final (location, panel) in _fields) {
        testWidgets(
          'the text of the search of ${panel ?? location} stands level with its '
          'icon at $width, scale $scale',
          (tester) async {
            tester.platformDispatcher.textScaleFactorTestValue = scale;
            addTearDown(
              tester.platformDispatcher.clearTextScaleFactorTestValue,
            );
            await demoAt(tester, Size(width, 2400));
            await browserBackTo(tester, location);
            // A wide Overview's panels keep a field of their own.
            final own = panel != null && width >= 600;
            final said = own ? 'Search $panel' : 'Search';
            final bars = find.byWidgetPredicate(
              (widget) => widget is TableFilterBar,
            );
            // Where the bar is folded the field stands behind an icon.
            final icons = find.descendant(
              of: bars,
              matching: find.byTooltip('Search'),
            );
            if (!own && icons.evaluate().isNotEmpty) {
              final icon = panel == 'Stations' ? icons.last : icons.first;
              await tester.ensureVisible(icon);
              await tester.tap(icon);
              await tester.pumpAndSettle();
            }
            final field = own
                ? find.byKey(ValueKey('overview-search-$panel'))
                : find.descendant(of: bars, matching: find.byType(SearchField));
            await tester.ensureVisible(field);
            await tester.pumpAndSettle();
            expectSearchLevel(tester, field, hint: said);
            await tester.enterText(field, 'station');
            await tester.pumpAndSettle();
            expectSearchLevel(tester, field);
          },
        );
      }
    }
  }
}
