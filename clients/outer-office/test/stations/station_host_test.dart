import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/stations/station_host.dart';
import 'package:outer_office/stations/station_hub.dart';

const _station = 'worker';

StationSummary _summary() => StationSummary.fromJson({
  'station_id': _station,
  'healthy': false,
  'headquarters': false,
  'seen': 1000,
  'roles': ['execution'],
  'running': 0,
  'capacity': 2,
  'operations': <String>[],
});

Future<void> _pump(WidgetTester tester, Widget body) async {
  tester.view
    ..physicalSize = const Size(1000, 1200)
    ..devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(MaterialApp(home: Scaffold(body: body)));
  await tester.pumpAndSettle();
}

const _pending = {
  'id': 'repair-1',
  'station': _station,
  'verb': 'install',
  'args': ['r5', 'm.json', 'ab'],
  'args_sha256': '00',
  'asked_by': 'charge:m',
  'reason': 'r5 fixes the check-in',
  'asked_at': 1.0,
  'expires_at': 9.0e9,
  'state': 'pending',
};

MissionBoard _board(List<String> actions, MockClientHandler handler) {
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    pollInterval: null,
    client: MockClient(handler),
  );
  board.accessToken = 'user-token';
  board.loading = false;
  board.userSession = UserSessionSummary(
    personId: 'person-op',
    name: 'Operator',
    displayName: 'Operator',
    groups: const [],
    expiresAt: 0,
    operations: const [],
    stations: [UserStationAccess(stationId: _station, actions: actions)],
  );
  addTearDown(board.dispose);
  return board;
}

void main() {
  testWidgets('the Host tab shows only to who holds station.host', (
    tester,
  ) async {
    final held = _board([
      'station.read',
      'station.host',
    ], (_) async => http.Response('{}', 404));
    final none = _board([
      'station.read',
    ], (_) async => http.Response('{}', 404));
    expect(stationHubTabs(held, _summary()), contains('host'));
    expect(stationHubTabs(none, _summary()), isNot(contains('host')));
  });

  testWidgets(
    'status prints what the host said as data, and a repair the profile holds shows its request',
    (tester) async {
      final calls = <String>[];
      final board = _board(['station.read', 'station.host'], (request) async {
        calls.add('${request.method} ${request.url.path}');
        if (request.url.path == '/v1/user/stations/worker/host/requests') {
          return http.Response(
            jsonEncode({
              'station': _station,
              'requests': [_pending],
            }),
            200,
          );
        }
        if (request.url.path == '/v1/user/stations/worker/host/status') {
          return http.Response(
            jsonEncode({
              'outcome': 'ran',
              'verb': 'status',
              'ok': true,
              'code': 0,
              'stdout': '{"ok":true}',
              'stderr': '',
              'truncated': false,
              'timed_out': false,
            }),
            200,
          );
        }
        if (request.url.path == '/v1/user/stations/worker/host/repair') {
          final body = jsonDecode(request.body) as Map<String, dynamic>;
          expect((body['ask'] as Map)['verb'], 'restart');
          expect(body['reason'], 'dark since noon');
          return http.Response(
            jsonEncode({
              'outcome': 'refused',
              'reason': 'policy careful: repair.permitted',
            }),
            403,
          );
        }
        return http.Response(jsonEncode({'error': 'unexpected'}), 404);
      });
      await _pump(tester, StationHostPanel(board: board, station: _summary()));

      // The waiting request is listed, and this person may not decide it.
      expect(
        find.byKey(const ValueKey('host-request-repair-1')),
        findsOneWidget,
      );
      expect(find.byKey(const ValueKey('host-approve-repair-1')), findsNothing);

      await tester.tap(find.byKey(const ValueKey('host-status-button')));
      await tester.pumpAndSettle();
      expect(find.text('{"ok":true}'), findsOneWidget);
      expect(
        find.textContaining('It is data written on that host'),
        findsOneWidget,
      );

      await tester.enterText(
        find.byKey(const ValueKey('host-reason-input')),
        'dark since noon',
      );
      await tester.tap(find.byKey(const ValueKey('host-repair-button')));
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('host-refused')), findsOneWidget);
      expect(find.textContaining('repair.permitted'), findsOneWidget);
    },
  );

  testWidgets('a person with approval.decide approves a request from the tab', (
    tester,
  ) async {
    var decided = false;
    final board = _board(['station.read', 'station.host', 'approval.decide'], (
      request,
    ) async {
      if (request.url.path ==
              '/v1/user/stations/worker/host/requests/repair-1/decide' &&
          request.method == 'POST') {
        expect(jsonDecode(request.body), {'approve': true});
        decided = true;
        return http.Response(
          jsonEncode({
            ..._pending,
            'state': 'approved',
            'decided_by': 'person:op',
          }),
          200,
        );
      }
      return http.Response(
        jsonEncode({
          'station': _station,
          'requests': [
            {..._pending, if (decided) 'state': 'approved'},
          ],
        }),
        200,
      );
    });
    await _pump(tester, StationHostPanel(board: board, station: _summary()));
    await tester.tap(find.byKey(const ValueKey('host-approve-repair-1')));
    await tester.pumpAndSettle();
    expect(decided, isTrue);
    expect(find.textContaining('approved'), findsWidgets);
    expect(find.byKey(const ValueKey('host-approve-repair-1')), findsNothing);
  });

  testWidgets('without station.host the panel says what it needs', (
    tester,
  ) async {
    final board = _board([
      'station.read',
    ], (_) async => http.Response('{}', 404));
    await _pump(tester, StationHostPanel(board: board, station: _summary()));
    expect(
      find.text('Requires station.host on station:worker.'),
      findsOneWidget,
    );
  });
}
