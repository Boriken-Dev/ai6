import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/chat_region.dart' show MoneypennyButton;
import 'package:outer_office/shell/oo_shell.dart' show OoPage;
import 'package:outer_office/shell/top_bar.dart' show AttentionBell;

import 'links_test.dart' show demoAt;
import 'routes_test.dart' show locations;

const phone = Size(420, 900);

/// The demo's Run that holds a request to sign, and one that is working.
const asking = '/runs?operation_id=G&run_id=4f1c09d2-preview-run-010';
const working = '/runs?operation_id=G&run_id=preview-run-007';

Finder _inBar(Finder finder) =>
    find.descendant(of: find.byType(AppBar), matching: finder);

void main() {
  testWidgets('on a phone an open Run has one heading: the bar with Back, its '
      'name, Operation and Run', (tester) async {
    await demoAt(tester, asking, size: phone);
    expect(find.byType(AppBar), findsOneWidget);
    expect(_inBar(find.byTooltip('Back to the Runs')), findsOneWidget);
    expect(_inBar(find.text('release-2-4')), findsOneWidget);
    expect(_inBar(find.text('harbor · Run 4f1c09d2')), findsOneWidget);
    expect(_inBar(find.byType(MoneypennyButton)), findsOneWidget);
    expect(_inBar(find.byTooltip('Run menu')), findsOneWidget);
    expect(_inBar(find.text('Runs')), findsNothing);
    expect(find.byType(AttentionBell), findsNothing);
    // Nothing of it is said again under the bar. (The list stays built under the Run.)
    expect(find.text(OoPage.runs.purpose), findsNothing);
    expect(find.byTooltip('Back to the Runs'), findsOneWidget);
    expect(find.byTooltip('Run menu'), findsOneWidget);
    expect(find.text('release-2-4').hitTestable(), findsOneWidget);
    expect(find.text('Run 4f1c09d2'), findsNothing);
    // The request says what the Run waits for.
    expect(find.text('blocked · green ink').hitTestable(), findsNothing);
    expect(find.text('Waiting for green ink'), findsOneWidget);
  });

  testWidgets('on a phone the bar\'s menu holds what the breadcrumb linked', (
    tester,
  ) async {
    final reported = await demoAt(tester, working, size: phone);
    await tester.tap(find.byTooltip('Run menu'));
    await tester.pumpAndSettle();
    expect(find.text('Copy Run ID'), findsOneWidget);
    expect(find.text('Open Operation'), findsOneWidget);
    await tester.tap(find.text('Open Mission'));
    await tester.pumpAndSettle();
    expect(
      locations(reported).last.$1,
      startsWith('/missions?operation_id=G&mission_id='),
    );
  });

  testWidgets('on a phone Back in the bar returns to the list and its bar', (
    tester,
  ) async {
    final reported = await demoAt(tester, asking, size: phone);
    await tester.tap(find.byTooltip('Back to the Runs'));
    await tester.pumpAndSettle();
    // The address's Operation said where the Run was; the list was filtered by nothing.
    expect(locations(reported).last.$1, '/runs');
    expect(_inBar(find.text('Runs')), findsOneWidget);
    expect(find.byKey(const Key('page-purpose')), findsOneWidget);
    expect(find.byType(AttentionBell), findsOneWidget);
  });

  testWidgets(
    'on a phone a Run with no request keeps its state under the bar',
    (tester) async {
      await demoAt(tester, working, size: phone);
      expect(_inBar(find.text('harbor · Run preview-')), findsOneWidget);
      expect(find.text('working').hitTestable(), findsOneWidget);
      expect(find.byTooltip('Back to the Runs'), findsOneWidget);
    },
  );

  testWidgets('a Run the board does not hold keeps the page\'s bar', (
    tester,
  ) async {
    await demoAt(tester, '/runs?run_id=no-such-run', size: phone);
    expect(_inBar(find.text('Runs')), findsOneWidget);
    expect(find.byTooltip('Back to the Runs'), findsOneWidget);
  });

  testWidgets('wider than a phone the open Run keeps its heading', (
    tester,
  ) async {
    await demoAt(tester, asking, size: const Size(900, 900));
    expect(_inBar(find.byTooltip('Back to the Runs')), findsNothing);
    expect(find.text(OoPage.runs.purpose), findsOneWidget);
    expect(find.text('Run 4f1c09d2'), findsOneWidget);
  });
}
