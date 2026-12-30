import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'routes_test.dart' show browserBackTo;
import 'search_level.dart';
import 'shell_test.dart' show demoAt;

/// Each page with a search field: where it is, the field's key and what it hints.
const _fields = [
  ('/overview', 'overview-search-Operations', 'Search Operations'),
  ('/overview', 'overview-search-Stations', 'Search Stations'),
  ('/audit', 'table-search', 'Search records (/)'),
  ('/runs', 'runs-search', 'Search Runs (/)'),
];

void main() {
  for (final width in [1400.0, 420.0]) {
    for (final scale in [1.0, 1.3]) {
      for (final (location, key, hint) in _fields) {
        testWidgets(
          'the text of $key stands level with its icon at $width, scale $scale',
          (tester) async {
            tester.platformDispatcher.textScaleFactorTestValue = scale;
            addTearDown(
              tester.platformDispatcher.clearTextScaleFactorTestValue,
            );
            await demoAt(tester, Size(width, 2400));
            await browserBackTo(tester, location);
            // On a phone the field stands behind an icon, and its hint names no key.
            final said = width < 600 ? hint.replaceAll(' (/)', '') : hint;
            final icon = find.descendant(
              of: find.byTooltip(said),
              matching: find.byIcon(Icons.search),
            );
            if (icon.evaluate().isNotEmpty) {
              await tester.ensureVisible(icon);
              await tester.tap(icon);
              await tester.pumpAndSettle();
            }
            final field = find.byKey(ValueKey(key));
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
