import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/routes/oo_route.dart' show OoRoute;
import 'package:outer_office/shell/attention_summary.dart';
import 'package:outer_office/shell/oo_shell.dart' show OoPage;
import 'package:outer_office/shell/top_bar.dart';

import 'attention_fake.dart';

/// A board whose summary lists [listed] Reports, out of [found] the gateway found.
MissionBoard _board({required int listed, required int found}) {
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    pollInterval: null,
  );
  board.attention = AttentionSummary.fromJson(
    attentionBody(
      items: [
        for (var index = 0; index < listed; index++)
          attentionEntry(
            id: 'report:r$index',
            kind: 'report',
            title: 'Notice $index',
            route: {'page': 'reports', 'report_id': 'r$index'},
          ),
      ],
      omitted: found - listed,
      current: found,
    ),
  );
  return board;
}

Future<void> _pump(
  WidgetTester tester,
  MissionBoard board, {
  ValueChanged<OoRoute>? onOpen,
}) async {
  addTearDown(board.dispose);
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: AttentionBell(
          board: board,
          pages: const [OoPage.reports],
          onOpen: onOpen ?? (_) {},
        ),
      ),
    ),
  );
}

void main() {
  testWidgets('the bell counts what the gateway found, not what it listed', (
    tester,
  ) async {
    await _pump(tester, _board(listed: 100, found: 105));
    expect(
      find.descendant(of: find.byType(Badge), matching: find.text('105')),
      findsOneWidget,
    );
    expect(find.byTooltip('Needs attention: 105'), findsOneWidget);
  });

  testWidgets('the menu says how many more were not shown', (tester) async {
    await _pump(tester, _board(listed: 100, found: 105));
    await tester.tap(find.byType(IconButton));
    await tester.pumpAndSettle();
    expect(find.textContaining('5 more not shown'), findsOneWidget);
  });

  testWidgets('the line saying more were not shown opens the Reports page', (
    tester,
  ) async {
    final opened = <OoRoute>[];
    await _pump(tester, _board(listed: 100, found: 105), onOpen: opened.add);
    await tester.tap(find.byType(IconButton));
    await tester.pumpAndSettle();
    final more = find.textContaining('5 more not shown');
    await tester.ensureVisible(more);
    await tester.pumpAndSettle();
    await tester.tap(more);
    await tester.pumpAndSettle();
    expect(opened.map((route) => route.page), [OoPage.reports]);
  });

  testWidgets('nothing is said to be missing when the whole list came', (
    tester,
  ) async {
    await _pump(tester, _board(listed: 3, found: 3));
    expect(find.text('3'), findsOneWidget);
    await tester.tap(find.byType(IconButton));
    await tester.pumpAndSettle();
    expect(find.textContaining('more not shown'), findsNothing);
  });
}
