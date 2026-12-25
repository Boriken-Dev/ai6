import 'package:caney/shell.dart' show TabStrip;
import 'package:flutter_test/flutter_test.dart';

/// The tab named [label] in a page's strip (caney's [TabStrip], which `OoTabs` draws).
Finder tabOf(String label) => find
    .descendant(of: find.byType(TabStrip), matching: find.text(label))
    .first;

/// The label of the tab the first strip shows.
String shownTab(WidgetTester tester) {
  final strip = tester.widget<TabStrip>(find.byType(TabStrip).first);
  return strip.tabs.firstWhere((tab) => tab.id == strip.selected).label;
}
