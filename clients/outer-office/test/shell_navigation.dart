import 'package:caney/shell.dart' show SectionRail, ShellFrame;
import 'package:flutter/semantics.dart' show SemanticsNode;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart'
    show EditableText, Navigator, RichText, SelectableText, Semantics, Tooltip;
import 'package:outer_office/shell/oo_link.dart' show OoLink;
import 'package:outer_office/theme/oo_backdrop.dart';

final _menu = find.byTooltip('Open navigation menu');
final _bar = find.byKey(ShellFrame.phoneBarKey);

/// The narrow window's way to the rail: the menu button, or a phone's **More**.
Finder get _opener => _bar.evaluate().isEmpty
    ? _menu
    : find.descendant(of: _bar, matching: find.text('More'));

bool get _narrow => _menu.evaluate().isNotEmpty || _bar.evaluate().isNotEmpty;

/// A phone's bottom bar entry [label], when it has one.
Finder _inBar(String label) =>
    find.descendant(of: _bar, matching: find.text(label));

/// The rail entry or, in a narrow window with the menu (or **More**) open, the entry [label] of
/// the rail it opened. The icon rail names its entries in tooltips.
Finder navLabel(String label) {
  final labelled = find.descendant(
    of: find.byType(SectionRail),
    matching: find.text(label),
  );
  return labelled.evaluate().isNotEmpty
      ? labelled
      : find.descendant(
          of: find.byType(SectionRail),
          matching: find.byWidgetPredicate(
            (widget) => widget is Tooltip && widget.message == label,
          ),
        );
}

/// Opens the page [label] from the rail, or from the menu drawer or **More** sheet in a narrow
/// window.
Future<void> openPage(WidgetTester tester, String label) async {
  if (_inBar(label).evaluate().isNotEmpty) {
    await tester.tap(_inBar(label));
    await tester.pumpAndSettle();
    return;
  }
  if (_narrow) {
    await tester.tap(_opener);
    await tester.pumpAndSettle();
  }
  await tester.ensureVisible(navLabel(label));
  await tester.pumpAndSettle();
  await tester.tap(navLabel(label));
  await tester.pumpAndSettle();
}

/// Whether the rail, or the menu drawer or **More** sheet in a narrow window, offers [label];
/// what was opened is closed again.
Future<bool> offersPage(WidgetTester tester, String label) async {
  if (_inBar(label).evaluate().isNotEmpty) return true;
  // With every page in the bar there is no More.
  final narrow = _narrow && _opener.evaluate().isNotEmpty;
  if (narrow) {
    await tester.tap(_opener);
    await tester.pumpAndSettle();
  }
  final found = navLabel(label).evaluate().isNotEmpty;
  if (narrow) {
    Navigator.of(tester.element(find.byType(SectionRail).first)).pop();
    await tester.pumpAndSettle();
  }
  return found;
}

/// Asserts that no wallpaper is painted behind or inside [target], which must be shown.
void expectNoBackdrop(Finder target) {
  expect(target, findsWidgets);
  expect(
    find.ancestor(of: target, matching: find.byType(OoBackdrop)),
    findsNothing,
  );
  expect(
    find.descendant(of: target, matching: find.byType(OoBackdrop)),
    findsNothing,
  );
}

/// Opens the hub of Station [id] from the Stations page, by its card's link.
Future<void> openStationHub(WidgetTester tester, String id) async {
  final link = find
      .ancestor(of: find.text(id), matching: find.byType(OoLink))
      .first;
  await tester.ensureVisible(link);
  await tester.tap(link);
  await tester.pumpAndSettle();
}

/// Asserts that [secret] is in no widget of the tree, hidden ones included, and in nothing a
/// screen reader is told. The test holds a semantics handle.
void expectForgotten(WidgetTester tester, String secret) {
  expect(
    find.byWidgetPredicate(
      (widget) => switch (widget) {
        RichText(:final text) => text.toPlainText().contains(secret),
        EditableText(:final controller) => controller.text.contains(secret),
        SelectableText(:final data) => data?.contains(secret) ?? false,
        _ => false,
      },
      skipOffstage: false,
    ),
    findsNothing,
  );
  bool told(SemanticsNode node) {
    var found = '${node.label} ${node.value} ${node.hint}'.contains(secret);
    node.visitChildren((child) {
      found = found || told(child);
      return !found;
    });
    return found;
  }

  final root = tester.binding.renderViews.first.owner!.semanticsOwner!;
  expect(told(root.rootSemanticsNode!), isFalse, reason: 'a screen reader');
}

/// Asserts that the phone's bar entry [label] is selected, or not, as a screen reader hears it.
/// The test holds a semantics handle.
void expectBarEntry(
  WidgetTester tester,
  String label, {
  required bool selected,
}) {
  final entry = find.descendant(
    of: _bar,
    matching: find.byWidgetPredicate(
      (widget) =>
          widget is Semantics &&
          (widget.properties.label?.startsWith(label) ?? false),
    ),
  );
  expect(entry, findsOneWidget, reason: label);
  expect(
    tester.getSemantics(entry),
    isSemantics(isSelected: selected),
    reason: label,
  );
}
