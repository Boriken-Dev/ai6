import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

/// Expects what the search field keyed [field] shows, its hint or what was typed, to stand on
/// the same middle as its search icon.
void expectSearchLevel(WidgetTester tester, Finder field, {String? hint}) {
  final icon = find.descendant(of: field, matching: find.byIcon(Icons.search));
  final middle = tester.getCenter(icon).dy;
  final typed = find.descendant(of: field, matching: find.byType(EditableText));
  expect(
    tester.getCenter(typed).dy,
    moreOrLessEquals(middle, epsilon: 1),
    reason: 'the typed text of $field against its icon',
  );
  if (hint != null) {
    final shown = find.descendant(of: field, matching: find.text(hint));
    expect(
      tester.getCenter(shown).dy,
      moreOrLessEquals(middle, epsilon: 1),
      reason: 'the hint of $field against its icon',
    );
  }
}
