import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/green_ink/green_ink_page.dart'
    show GreenInkRequestView;
import 'package:outer_office/main.dart';
import 'package:outer_office/routes/oo_route.dart';
import 'package:outer_office/shell/attention_summary.dart' show Attention;
import 'package:outer_office/shell/oo_shell.dart' show OoPage;
import 'package:outer_office/shell/runs_page.dart';

import 'green_ink_test.dart' show FakeGreenInk, signedIn;

/// The Runs page in a space of [width] by 800, opened on a Run that holds a request to sign.
Future<MissionBoard> _open(
  WidgetTester tester,
  FakeGreenInk gateway,
  double width,
) async {
  final board = await signedIn(gateway);
  addTearDown(board.dispose);
  board.runs = const [
    RunSummary(
      operationId: 'G',
      missionId: 'mission-007',
      runId: 'provider-id-007',
      state: 'blocked',
      reason: 'green-ink',
      attention: Attention.needsPerson,
      sequence: 1,
      updatedAt: 100,
      agent: '007',
    ),
  ];
  tester.view.physicalSize = Size(width, 800);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  var route = const OoRoute(OoPage.runs);
  await tester.pumpWidget(
    boardThemedApp(
      board,
      title: 'Runs',
      home: Scaffold(
        body: StatefulBuilder(
          builder: (context, setState) => RunsPage(
            board: board,
            route: route,
            onRoute: (next) => setState(() => route = next),
          ),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
  await tester.tap(find.byKey(const ValueKey(('run-row', 'provider-id-007'))));
  await tester.pumpAndSettle();
  return board;
}

final _sign = find.widgetWithText(FilledButton, 'Review and sign…');
final _reject = find.widgetWithText(OutlinedButton, 'Reject…');
final _more = find.byTooltip('More actions');
Finder _item(String label) => find.widgetWithText(MenuItemButton, label);

void main() {
  // 420 is a phone, where the actions are a bar under the Run; at 1100 the Run stands beside the
  // list, 400 wide.
  for (final width in [420.0, 1100.0]) {
    testWidgets('at $width the request\'s actions are one row: Reject, Review '
        'and sign, and a menu with the other two', (tester) async {
      await _open(tester, FakeGreenInk(), width);
      expect(_sign, findsOneWidget);
      expect(_more, findsOneWidget);
      final y = tester.getCenter(_sign).dy;
      expect(tester.getCenter(_reject).dy, y);
      expect(tester.getCenter(_more).dy, y);
      expect(
        tester.getCenter(_reject).dx,
        lessThan(tester.getCenter(_sign).dx),
      );
      expect(tester.getCenter(_sign).dx, lessThan(tester.getCenter(_more).dx));
      expect(find.text('Rework…'), findsNothing);
      expect(find.text('Talk it over…'), findsNothing);

      await tester.tap(_more);
      await tester.pumpAndSettle();
      expect(_item('Talk it over…'), findsOneWidget);
      await tester.tap(_item('Rework…'));
      await tester.pumpAndSettle();
      expect(find.text('Send back to Agent?'), findsOneWidget);
    });
  }

  for (final width in [360.0, 420.0, 500.0]) {
    testWidgets('at $width no line under the request\'s title begins with a '
        'separator', (tester) async {
      await _open(tester, FakeGreenInk(), width);
      final request = find.byType(GreenInkRequestView);
      Finder within(Finder finder) =>
          find.descendant(of: request, matching: finder);
      final left = tester
          .getTopLeft(within(find.text('push · origin:refs/heads/main')))
          .dx;
      final separators = within(
        find.byWidgetPredicate(
          (widget) =>
              widget is Text &&
              (widget.data?.trimLeft().startsWith('·') ?? false),
        ),
      );
      expect(separators, findsWidgets);
      for (var at = 0; at < separators.evaluate().length; at++) {
        expect(
          tester.getTopLeft(separators.at(at)).dx,
          greaterThan(left),
          reason: tester.widget<Text>(separators.at(at)).data,
        );
      }
    });
  }

  testWidgets('where the four fit they stand in one row with no menu', (
    tester,
  ) async {
    await _open(tester, FakeGreenInk(), 1000);
    expect(_more, findsNothing);
    final y = tester.getCenter(_sign).dy;
    for (final label in ['Reject…', 'Rework…', 'Talk it over…']) {
      final button = find.widgetWithText(OutlinedButton, label);
      expect(tester.getCenter(button).dy, y, reason: label);
    }
  });

  testWidgets('offline the actions in the menu are named, off, and say why', (
    tester,
  ) async {
    final gateway = FakeGreenInk();
    final board = await _open(tester, gateway, 420);
    gateway.down = true;
    await board.refresh();
    await tester.pumpAndSettle();
    expect(tester.widget<FilledButton>(_sign).onPressed, isNull);
    expect(tester.widget<OutlinedButton>(_reject).onPressed, isNull);
    await tester.tap(_more);
    await tester.pumpAndSettle();
    for (final label in ['Rework…', 'Talk it over…']) {
      expect(tester.widget<MenuItemButton>(_item(label)).onPressed, isNull);
    }
    // Under the row and again in the menu, which covers the row's line.
    expect(find.text('Signing needs a connection.'), findsNWidgets(2));
  });
}
