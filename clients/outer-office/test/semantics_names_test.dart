// A control a screen reader can press must have a name. The Operation menu of New Mission had
// none in the browser only (Flutter leaves its text field out of the semantics there), so run this
// file as well with `flutter test --platform chrome test/semantics_names_test.dart`.
import 'dart:ui' show SemanticsAction, Size;

import 'package:flutter/semantics.dart' show SemanticsNode;
import 'package:flutter_test/flutter_test.dart';

import 'shell_navigation.dart';
import 'new_mission_page_test.dart' show boardWith;
import 'shell_test.dart' show demoAt, railPages;
import 'work_views_test.dart' show openAt;

/// What a screen reader would find that can be pressed and has no name, on the screen now.
List<String> unnamedControls(WidgetTester tester) {
  final found = <String>[];
  void read(SemanticsNode node, String path, {bool inNamed = false}) {
    final data = node.getSemanticsData();
    final pressable =
        data.hasAction(SemanticsAction.tap) ||
        data.hasAction(SemanticsAction.longPress) ||
        data.hasAction(SemanticsAction.expand) ||
        data.hasAction(SemanticsAction.collapse) ||
        data.hasAction(SemanticsAction.increase) ||
        data.hasAction(SemanticsAction.setText) ||
        data.flagsCollection.isButton ||
        data.flagsCollection.isLink ||
        data.flagsCollection.isSlider ||
        data.flagsCollection.isTextField;
    final named =
        data.label.trim().isNotEmpty ||
        data.value.trim().isNotEmpty ||
        data.tooltip.trim().isNotEmpty;
    // caney's CommandLine leaves the copy button's own node inside the named one that says the same
    // (finding for caney); a screen reader lands on the named one (only a direct child of it is let pass).
    if (!data.flagsCollection.isHidden && pressable && !named && !inNamed) {
      found.add('$path (node ${node.id}, rect ${node.rect})');
    }
    node.visitChildren((child) {
      read(
        child,
        '$path/${data.label.split('\n').first}',
        inNamed: pressable && named,
      );
      return true;
    });
  }

  read(
    tester.binding.renderViews.first.owner!.semanticsOwner!.rootSemanticsNode!,
    '',
  );
  return found;
}

void main() {
  testWidgets('every control of every rail page and of New Mission has a '
      'name a screen reader hears', (tester) async {
    final semantics = tester.ensureSemantics();
    await demoAt(tester, const Size(1400, 1550));
    final nameless = <String, List<String>>{};
    for (final page in railPages) {
      await openPage(tester, page);
      final found = unnamedControls(tester);
      if (found.isNotEmpty) nameless[page] = found;
    }
    expect(nameless, isEmpty, reason: 'controls with no name');
    semantics.dispose();
  });

  testWidgets('every control of New Mission has a name a screen reader hears', (
    tester,
  ) async {
    final semantics = tester.ensureSemantics();
    final board = boardWith(['mission.read', 'mission.create'], []);
    addTearDown(board.dispose);
    await openAt(
      tester,
      board,
      '/new_mission?operation_id=G',
      size: const Size(1400, 1000),
    );
    expect(find.text('Mission title'), findsOneWidget);
    expect(unnamedControls(tester), isEmpty, reason: 'controls with no name');
    semantics.dispose();
  });
}
