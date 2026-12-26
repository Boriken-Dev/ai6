import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';

import 'routes_test.dart' show locations;
import 'tasks_test.dart' show FakeTasksGateway, tasksBoard;
import 'work_views_test.dart' show openAt;

void main() {
  testWidgets('a chip on the Missions page asks for via=assistant', (
    tester,
  ) async {
    final gateway = FakeTasksGateway();
    final board = tasksBoard(gateway);
    addTearDown(board.dispose);
    final reported = await openAt(tester, board, '/missions');
    await tester.tap(find.byKey(const ValueKey('missions-chip-assistant')));
    await tester.pumpAndSettle();

    final asked = gateway.requests.where(
      (r) => r.url.path == '/v1/missions' && r.url.queryParameters.isNotEmpty,
    );
    expect(asked.single.url.queryParameters, {'via': 'assistant'});
    expect(locations(reported).last.$1, '/missions?via=assistant');
  });

  testWidgets('Mine asks for mine=true', (tester) async {
    final gateway = FakeTasksGateway();
    final board = tasksBoard(gateway);
    addTearDown(board.dispose);
    await openAt(tester, board, '/missions');
    await tester.tap(find.byKey(const ValueKey('missions-chip-mine')));
    await tester.pumpAndSettle();
    final asked = gateway.requests.where(
      (r) => r.url.path == '/v1/missions' && r.url.queryParameters.isNotEmpty,
    );
    expect(asked.single.url.queryParameters, {'mine': 'true'});
  });

  testWidgets('in the preview a chip keeps the Missions the sample queued', (
    tester,
  ) async {
    final board = MissionBoard(
      apiOrigin: Uri.parse('https://oo.example'),
      demo: true,
      pollInterval: null,
    );
    addTearDown(board.dispose);
    await openAt(tester, board, '/missions?via=assistant');
    expect(find.textContaining('api-docs'), findsWidgets);
    expect(find.textContaining('flaky-login-test'), findsNothing);
  });

  testWidgets('a refused read behind a chip is an error, not an empty queue', (
    tester,
  ) async {
    final gateway = FakeTasksGateway()..missionsStatus = 500;
    final board = tasksBoard(gateway);
    addTearDown(board.dispose);
    await openAt(tester, board, '/missions');
    await tester.tap(find.byKey(const ValueKey('missions-chip-assistant')));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('missions-chip-error')), findsOneWidget);
    expect(find.textContaining('answered 500'), findsOneWidget);
    expect(find.text('No Missions match these filters.'), findsNothing);
  });
}
