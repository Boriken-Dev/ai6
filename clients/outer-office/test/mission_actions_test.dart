import 'dart:convert';
import 'dart:ui' show Size;

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart' show TextField;
import 'package:outer_office/controls/mission_actions.dart';
import 'package:outer_office/main.dart';

import 'shell_navigation.dart';

/// A signed-in board whose gateway shows one Mission with an earlier, queued run and a
/// later, working one; every request is kept in [requests].
Future<MissionBoard> signedIn(
  List<http.Request> requests, {
  List<String> actions = const ['mission.read', 'mission.control'],
  Map<String, Object?> Function(Map<String, dynamic> body)? control,
  String current = 'working',
  (int, String)? refuse,
}) async {
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    pollInterval: null,
    client: MockClient((request) async {
      requests.add(request);
      final path = request.url.path;
      if (path == '/v1/auth/login') {
        return http.Response(jsonEncode({'token': 'user-token'}), 201);
      }
      if (path.endsWith('/actions')) {
        if (refuse case (final code, final text)) {
          return http.Response(text, code);
        }
        final body = jsonDecode(request.body) as Map<String, dynamic>;
        return http.Response(jsonEncode(control!(body)), 202);
      }
      if (path == '/v1/attach-grants' || path == '/v1/user/attach-grants') {
        return http.Response('refused', 403);
      }
      return http.Response(switch (path) {
        '/v1/board' => jsonEncode([
          {
            'operation_id': 'operation-alpha',
            'mission_id': 'mission-007',
            'run_id': 'claude-session-001',
            'state': 'queued',
            'sequence': 9,
            'updated_at': 100.0,
          },
          {
            'operation_id': 'operation-alpha',
            'mission_id': 'mission-007',
            'run_id': 'claude-session-002',
            'state': current,
            'sequence': 2,
            'updated_at': 200.0,
          },
        ]),
        '/v1/missions' => '[]',
        '/v1/stations' => jsonEncode({
          'headquarters_station': null,
          'stations': [],
        }),
        '/v1/user/profile' => jsonEncode({
          'person_id': 'operator-007',
          'name': 'operator',
          'display_name': null,
          'groups': [],
          'expires_at': 1_900_000_000,
          'operations': [
            {'operation_id': 'operation-alpha', 'actions': actions},
          ],
          'stations': [],
        }),
        _ => throw StateError('unexpected request to $path'),
      }, 200);
    }),
  );
  await board.login('operator', 'secret');
  return board;
}

Map<String, Object?> outcome(
  String action,
  String status, {
  String? state,
  String? reason,
}) => {
  'control_id': 'control-1',
  'operation_id': 'operation-alpha',
  'mission_id': 'mission-007',
  'action': action,
  'station_id': 'station-alpha',
  'status': status,
  'state': state,
  'reason': reason,
};

void main() {
  test('each control is offered only in the states its Station accepts', () {
    Map<String, String?> offered(String? state, {bool permitted = true}) => {
      for (final option in missionControls(state: state, permitted: permitted))
        option.action: option.unavailable,
    };

    final working = offered('working');
    expect(working['cancel'], isNull);
    expect(working['interrupt'], isNull);
    expect(working['resume'], contains('parked, blocked or stalled'));
    expect(working['retry'], contains('stalled or finished'));

    final stalled = offered('stalled');
    expect(stalled['retry'], isNull);
    expect(stalled['resume'], isNull);
    expect(stalled['interrupt'], contains('working Run'));

    final failed = offered('failed');
    expect(failed['retry'], isNull);
    expect(failed['cancel'], 'The Mission already ended (failed).');
    expect(failed['resume'], isNotNull);

    expect(offered('queued')['retry'], 'The Mission is already queued.');
    expect(offered('quarantined')['retry'], contains('release its Agent'));
    expect(offered('parked')['resume'], isNull);

    final denied = offered('working', permitted: false);
    expect(denied.values.toSet(), {
      'Your account lacks mission.control in this Operation.',
      'Your account lacks mission.create in this Operation.',
    });

    // A retake is for a failed Mission, and needs mission.create instead.
    Map<String, String?> retaking(String state, {required bool mayRetake}) => {
      for (final option in missionControls(
        state: state,
        permitted: false,
        mayRetake: mayRetake,
      ))
        option.action: option.unavailable,
    };
    expect(retaking('failed', mayRetake: true)['retake'], isNull);
    expect(
      retaking('working', mayRetake: true)['retake'],
      contains('failed Mission'),
    );
    expect(
      retaking('failed', mayRetake: false)['retake'],
      'Your account lacks mission.create in this Operation.',
    );
  });

  test('the most recently updated Run carries the Mission state', () {
    const earlier = RunSummary(
      operationId: 'G',
      missionId: 'm',
      runId: 'first',
      state: 'queued',
      sequence: 40,
      updatedAt: 10,
    );
    const later = RunSummary(
      operationId: 'G',
      missionId: 'm',
      runId: 'second',
      state: 'working',
      sequence: 1,
      updatedAt: 20,
    );
    expect(currentRun([earlier, later])?.runId, 'second');
    expect(currentRun([later, earlier])?.runId, 'second');
    expect(currentRun(const []), isNull);

    const unreported = RunSummary(
      operationId: 'G',
      missionId: 'm',
      runId: 'unreported',
      state: 'parked',
      sequence: 50,
    );
    expect(
      currentRun([unreported, earlier])?.runId,
      'first',
      reason: 'a Run with no update time counts as oldest',
    );
    expect(
      currentRun([unreported, unreported])?.state,
      'parked',
      reason: 'the first of equals',
    );
    const alsoAt20 = RunSummary(
      operationId: 'G',
      missionId: 'm',
      runId: 'also',
      state: 'stalled',
      sequence: 99,
      updatedAt: 20,
    );
    expect(currentRun([later, alsoAt20])?.runId, 'second');
    expect(currentRun([alsoAt20, later])?.runId, 'also');
  });

  testWidgets('the action menu explains unavailable controls and interrupts', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(900, 1000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    final requests = <http.Request>[];
    final board = await signedIn(
      requests,
      control: (body) {
        expect(body['action'], 'interrupt');
        expect(body['run_id'], 'claude-session-002');
        expect(body['idempotency_key'], startsWith('oo-'));
        return outcome('interrupt', 'applied', state: 'blocked');
      },
    );
    addTearDown(board.dispose);
    await tester.pumpWidget(
      OuterOfficeApp(board: board, desktopWindows: false),
    );
    await openPage(tester, 'Missions');

    await tester.tap(find.byTooltip('Mission actions'));
    await tester.pumpAndSettle();
    expect(find.text('Cancel Mission'), findsOneWidget);
    expect(find.text('Interrupt Run'), findsOneWidget);
    expect(
      find.text(
        'Only a stalled or finished Mission can be retried; cancel it first.',
      ),
      findsOneWidget,
    );
    expect(
      find.text('Only a parked, blocked or stalled Mission can resume.'),
      findsOneWidget,
    );
    // A disabled entry does nothing.
    await tester.tap(find.text('Resume Mission'), warnIfMissed: false);
    await tester.pumpAndSettle();
    expect(find.text('Resume Mission mission-007?'), findsNothing);

    await tester.tap(find.text('Interrupt Run'));
    await tester.pumpAndSettle();
    expect(find.text('Interrupt the Run?'), findsOneWidget);
    await tester.tap(find.text('Interrupt'));
    await tester.pumpAndSettle();

    expect(
      requests.where((request) => request.url.path.endsWith('/actions')),
      hasLength(1),
    );
    expect(
      requests.last.url.path,
      isNot(endsWith('/actions')),
      reason: 'the board refreshes after the outcome',
    );
    expect(
      find.text('Interrupt Run applied · Mission is blocked'),
      findsNWidgets(2),
    );
  });

  testWidgets('a cancel the Station rejects says why', (tester) async {
    final requests = <http.Request>[];
    final board = await signedIn(
      requests,
      control: (body) {
        expect(body, containsPair('action', 'cancel'));
        expect(body.containsKey('run_id'), isFalse);
        return outcome(
          'cancel',
          'rejected',
          state: 'working',
          reason: 'Station "station-beta" holds this Mission\'s Run',
        );
      },
    );
    addTearDown(board.dispose);
    await tester.pumpWidget(
      OuterOfficeApp(board: board, desktopWindows: false),
    );
    await openPage(tester, 'Missions');

    await tester.tap(find.byTooltip('Mission actions'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Cancel Mission'));
    await tester.pumpAndSettle();
    expect(find.text('Cancel Mission mission-007?'), findsOneWidget);
    expect(find.byType(TextField), findsNothing);
    await tester.tap(find.text('Cancel Mission').last);
    await tester.pumpAndSettle();
    expect(
      find.text(
        'Cancel Mission rejected by station-alpha: '
        'Station "station-beta" holds this Mission\'s Run',
      ),
      findsWidgets,
    );
  });

  test('the control status line tells delivery from application', () {
    ControlStatusSummary read(Map<String, Object?> json) =>
        ControlStatusSummary.fromJson({
          ...outcome('cancel', 'queued'),
          ...json,
        });

    final queued = read({});
    expect(queued.describe(), contains('sent to station-alpha'));

    final delivered = read({'status': 'delivered', 'delivered_at': 12.5});
    expect(delivered.deliveredAt, 12.5);
    expect(delivered.appliedAt, isNull);
    expect(
      delivered.describe(),
      'Cancel Mission taken by station-alpha · waiting for its outcome',
    );

    final applied = read({
      'status': 'applied',
      'state': 'abandoned',
      'delivered_at': 12.5,
      'applied_at': 13.0,
    });
    expect(applied.appliedAt, 13.0);
    expect(applied.describe(), 'Cancel Mission applied · Mission is abandoned');
    expect(applied.isOpen, isFalse);
  });

  test('a cancel names the unreadable records it was routed past', () {
    final queued = ControlStatusSummary.fromJson({
      ...outcome('cancel', 'queued'),
      'passed_over': [
        {
          'family': 'Run record',
          'key': 'record-g',
          'position': 'line 1 column 5',
        },
        {'family': 'leases'},
      ],
    });
    expect(queued.passedOver, [
      'Run record "record-g" (line 1 column 5)',
      'leases',
    ]);
    expect(
      queued.describe(),
      'Cancel Mission sent to station-alpha · waiting for its outcome'
      ' · passed over unreadable: Run record "record-g" (line 1 column 5), '
      'leases',
    );
    expect(
      ControlStatusSummary.fromJson(outcome('cancel', 'queued')).passedOver,
      isEmpty,
    );
  });

  test('a control no Station took is told from one it took and left', () {
    ControlStatusSummary expired(String status, String reason) =>
        ControlStatusSummary.fromJson({
          ...outcome('cancel', status, reason: reason),
        });

    final undelivered = expired(
      'expired_undelivered',
      'Station station-alpha never took it; its last check-in was 90 s before it expired',
    );
    expect(undelivered.isOpen, isFalse);
    expect(
      undelivered.describe(),
      'Cancel Mission expired, never delivered: Station station-alpha never '
      'took it; its last check-in was 90 s before it expired',
    );

    final unanswered = expired(
      'expired_unanswered',
      'Station station-alpha took it and never answered',
    );
    expect(unanswered.isOpen, isFalse);
    expect(
      unanswered.describe(),
      'Cancel Mission expired, delivered but never answered: Station '
      'station-alpha took it and never answered',
    );
  });

  test('an expired control is a refused request', () async {
    for (final status in ['expired_undelivered', 'expired_unanswered']) {
      final requests = <http.Request>[];
      final board = await signedIn(
        requests,
        control: (body) => outcome('cancel', status, reason: 'gone'),
      );
      addTearDown(board.dispose);
      await board.requestControl(
        operationId: 'operation-alpha',
        missionId: 'mission-007',
        action: 'cancel',
        wait: Duration.zero,
      );
      expect(
        board.requests[('operation-alpha', 'mission-007')]?.stage,
        ControlStage.refused,
        reason: status,
      );
    }
  });

  test('a 409 says what the gateway answered', () async {
    for (final answer in [
      'Run claude-session-001 is not the Mission\'s current Run: the Run it '
          'was for has ended',
      'Run run-9 holds verification of this Mission',
    ]) {
      final board = await signedIn(<http.Request>[], refuse: (409, answer));
      addTearDown(board.dispose);
      await expectLater(
        board.requestControl(
          operationId: 'operation-alpha',
          missionId: 'mission-007',
          action: 'interrupt',
          runId: 'claude-session-001',
        ),
        throwsA(
          isA<StateError>().having(
            (error) => error.message,
            'message',
            contains(answer),
          ),
        ),
      );
      expect(board.requests, isEmpty, reason: 'the request is dropped');
    }
    // An empty answer still says something.
    final board = await signedIn(<http.Request>[], refuse: (409, ''));
    addTearDown(board.dispose);
    await expectLater(
      board.requestControl(
        operationId: 'operation-alpha',
        missionId: 'mission-007',
        action: 'cancel',
      ),
      throwsA(
        isA<StateError>().having(
          (error) => error.message,
          'message',
          allOf(contains('Run'), isNot(contains('moved on'))),
        ),
      ),
    );
  });

  testWidgets('a retry of a failed Mission names the Agent it goes to', (
    tester,
  ) async {
    final requests = <http.Request>[];
    final board = await signedIn(
      requests,
      current: 'failed',
      control: (body) {
        expect(body['action'], 'retry');
        expect(body['agent'], '008');
        expect(body.containsKey('message'), isFalse);
        return outcome('retry', 'applied', state: 'queued');
      },
    );
    addTearDown(board.dispose);
    await tester.pumpWidget(
      OuterOfficeApp(board: board, desktopWindows: false),
    );
    await openPage(tester, 'Missions');

    await tester.tap(find.byTooltip('Mission actions'));
    await tester.pumpAndSettle();
    expect(find.text('The Mission already ended (failed).'), findsOneWidget);
    await tester.tap(find.text('Retry Mission'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), ' 008 ');
    await tester.tap(find.text('Retry'));
    await tester.pumpAndSettle();
    expect(
      find.text('Retry Mission applied · Mission is queued'),
      findsWidgets,
    );
  });

  testWidgets(
    'a failed Mission is retaken with mission.create alone, once confirmed',
    (tester) async {
      final requests = <http.Request>[];
      final board = await signedIn(
        requests,
        actions: const ['mission.read', 'mission.create'],
        current: 'failed',
        control: (body) {
          expect(body['action'], 'retake');
          expect(body.containsKey('agent'), isFalse);
          expect(body.containsKey('message'), isFalse);
          return outcome('retake', 'applied', state: 'queued');
        },
      );
      addTearDown(board.dispose);
      await tester.pumpWidget(
        OuterOfficeApp(board: board, desktopWindows: false),
      );
      await openPage(tester, 'Missions');

      await tester.tap(find.byTooltip('Mission actions'));
      await tester.pumpAndSettle();
      // Without mission.control the other controls stay off; the retake is on.
      expect(
        find.text('Your account lacks mission.control in this Operation.'),
        findsNWidgets(4),
      );
      await tester.tap(find.text('Retake Mission'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Retake'));
      await tester.pumpAndSettle();
      expect(
        find.text('Retake Mission applied · Mission is queued'),
        findsWidgets,
      );
    },
  );

  testWidgets('without mission.control every control is disabled', (
    tester,
  ) async {
    final requests = <http.Request>[];
    final board = await signedIn(requests, actions: const ['mission.read']);
    addTearDown(board.dispose);
    await tester.pumpWidget(
      OuterOfficeApp(board: board, desktopWindows: false),
    );
    await openPage(tester, 'Missions');

    await tester.tap(find.byTooltip('Mission actions'));
    await tester.pumpAndSettle();
    expect(
      find.text('Your account lacks mission.control in this Operation.'),
      findsNWidgets(4),
    );
    await tester.tap(find.text('Cancel Mission'), warnIfMissed: false);
    await tester.pumpAndSettle();
    expect(find.text('Cancel Mission mission-007?'), findsNothing);
    expect(
      requests.where((request) => request.url.path.endsWith('/actions')),
      isEmpty,
    );
  });

  testWidgets('closing a Run view sends no control', (tester) async {
    tester.view.physicalSize = const Size(1600, 1000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    final requests = <http.Request>[];
    final board = await signedIn(requests);
    addTearDown(board.dispose);
    await tester.pumpWidget(
      OuterOfficeApp(board: board, desktopWindows: false),
    );
    await openPage(tester, 'Missions');

    await tester.tap(find.text('claude-session-002'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Close Run details'));
    await tester.pumpAndSettle();
    expect(
      requests.where((request) => request.url.path.endsWith('/actions')),
      isEmpty,
    );
  });
}
