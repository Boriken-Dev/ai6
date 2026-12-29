import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/sleepers/sleeper_summary.dart';

import 'shell_navigation.dart';

Map<String, Object?> sleeper(
  String name, {
  String authorization = 'authorized',
  bool enabled = true,
  bool standing = false,
  String? on,
  Map<String, Object?>? last,
  double? next = 1_900_000_000,
  String? pinProblem,
  List<String> loadouts = const [],
  String? loadoutProblem,
  String? sweep,
  String? deletedMission,
}) => {
  'name': name,
  'title': 'Title of $name',
  'trigger': on == null ? 'schedule' : 'event',
  'schedule': on == null ? '0 3 * * *' : '',
  'on': on,
  'agent': null,
  'role': 'maintenance',
  'stations': <String>[],
  'standing': standing,
  'resume': false,
  'enabled': enabled,
  'authorization': authorization,
  'authorized_by': authorization == 'waiting' ? null : 'operator',
  'next_window': on == null ? next : null,
  'last': last,
  'not_fired': null,
  'pin_problem': pinProblem,
  'loadouts': loadouts,
  'loadout_problem': loadoutProblem,
  'sweep': sweep,
  'deleted_mission': deletedMission,
  'run_now_waiting': false,
};

Map<String, Object?> window(
  String state, {
  String mission = 'mission-1',
  String? reason,
}) => {
  'window': '20261124T0300Z',
  'fired_at': 1_800_000_000.0,
  'mission_id': mission,
  'handle': 'G-nightly-1',
  'state': state,
  'reason': reason,
};

/// A signed-in board over a gateway that serves [sleepers] of Operation G, and Operation L's
/// nothing; [verbs] collects what was posted and [refuse] makes a POST answer 409 in its words.
Future<MissionBoard> signedIn(
  List<Uri> asked, {
  List<String> actions = const ['mission.read'],
  List<Map<String, Object?>>? sleepers,
  List<(String, Object?)>? verbs,
  String? refuse,
  int refuseStatus = 409,
}) async {
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    pollInterval: null,
    client: MockClient((request) async {
      final path = request.url.path;
      if (path == '/v1/auth/login') {
        return http.Response(jsonEncode({'token': 'user-token'}), 201);
      }
      expect(request.headers['authorization'], 'Bearer user-token');
      if (path.contains('/sleepers')) {
        if (request.method == 'POST') {
          verbs?.add((path, request.body));
          if (refuse != null) {
            return http.Response(jsonEncode({'error': refuse}), refuseStatus);
          }
          return http.Response(
            jsonEncode({'state': 'fired', 'window': 'manual-20261129T100000Z'}),
            200,
          );
        }
        asked.add(request.url);
        final operation = request.url.pathSegments[3];
        return http.Response(
          jsonEncode({
            'operation_id': operation,
            'sleepers': operation == 'G'
                ? sleepers ??
                      [
                        sleeper('nightly', last: window('done')),
                        sleeper(
                          'ci-failures',
                          on: 'source:github:check_failed',
                          authorization: 'changed',
                        ),
                      ]
                : [sleeper('weekly', authorization: 'waiting')],
          }),
          200,
        );
      }
      return http.Response(switch (path) {
        '/v1/board' || '/v1/missions' || '/v1/user/audit' => '[]',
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
            {'operation_id': 'G', 'actions': actions},
            {'operation_id': 'L', 'actions': actions},
          ],
          'roster': [],
          'stations': [],
        }),
        _ => throw StateError('unexpected request to $path'),
      }, 200);
    }),
  );
  await board.login('operator', 'secret');
  return board;
}

Future<void> open(WidgetTester tester, MissionBoard board) async {
  // Tall enough that the table builds every row.
  tester.view.physicalSize = const Size(1400, 3200);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(OuterOfficeApp(board: board, desktopWindows: false));
  await openPage(tester, 'Sleepers');
  await tester.pumpAndSettle();
}

void main() {
  test('a schedule reads in words and an event names its source', () {
    expect(cronWords('0 3 * * *'), 'Every day at 03:00 UTC');
    expect(cronWords('30 6 * * 1'), 'Every Monday at 06:30 UTC');
    expect(cronWords('*/15 * * * *'), 'Every 15 minutes');
    expect(cronWords('0 3 1 * *'), 'Cron 0 3 1 * * UTC');
    expect(
      eventWords('source:github:check_failed'),
      'When github reports check_failed',
    );
  });

  testWidgets('the table reads every Operation and links to the last Mission', (
    tester,
  ) async {
    final asked = <Uri>[];
    final board = await signedIn(asked);
    addTearDown(board.dispose);
    await open(tester, board);

    expect(asked.map((url) => url.path).toSet(), {
      '/v1/user/operations/G/sleepers',
      '/v1/user/operations/L/sleepers',
    }, reason: 'All Operations is the default');
    expect(find.text('All Operations'), findsOneWidget);
    expect(find.text('nightly'), findsOneWidget);
    expect(find.text('weekly'), findsOneWidget, reason: "Operation L's row");
    expect(find.text('Every day at 03:00 UTC'), findsWidgets);
    expect(
      find.text('When github reports check_failed'),
      findsOneWidget,
      reason: 'an event Sleeper shows its trigger where a schedule would be',
    );
    expect(find.text('When its event comes'), findsOneWidget);
    expect(find.text('Edited since it was authorized'), findsOneWidget);
    expect(find.text('Waiting for authorization'), findsOneWidget);
    expect(find.text('G-nightly-1 · done'), findsOneWidget);

    await tester.tap(find.text('G-nightly-1 · done'));
    await tester.pumpAndSettle();
    expect(
      find.textContaining('mission-1'),
      findsWidgets,
      reason: "the row's last window opens its Mission",
    );
  });

  testWidgets(
    'the page has one Add filter, the table\'s, with the Sleeper field',
    (tester) async {
      final board = await signedIn(<Uri>[]);
      addTearDown(board.dispose);
      await open(tester, board);
      expect(find.text('Add filter'), findsOneWidget);
      await tester.tap(find.text('Add filter'));
      await tester.pumpAndSettle();
      expect(find.widgetWithText(SubmenuButton, 'sleeper'), findsOneWidget);
    },
  );

  testWidgets('Authorize, Revoke, Disable and Run now need mission.control', (
    tester,
  ) async {
    final board = await signedIn(<Uri>[]);
    addTearDown(board.dispose);
    await open(tester, board);
    expect(find.text('Authorize'), findsNothing);
    expect(find.text('Authorize the edit'), findsNothing);
    expect(find.text('Run now'), findsNothing);
    expect(find.text('Revoke'), findsNothing);
    expect(find.text('Needs mission.control to change'), findsWidgets);
  });

  testWidgets("a refusal shows in the gateway's own words", (tester) async {
    final verbs = <(String, Object?)>[];
    final board = await signedIn(
      <Uri>[],
      actions: const ['mission.read', 'mission.control'],
      verbs: verbs,
      refuse: 'Sleeper ci-failures was not run: it was edited since it was authorized',
    );
    addTearDown(board.dispose);
    await open(tester, board);
    expect(find.text('Authorize the edit'), findsOneWidget);
    expect(find.text('Authorize'), findsOneWidget, reason: "L's waiting one");

    await tester.tap(find.text('Run now').first);
    await tester.pumpAndSettle();
    expect(verbs.single.$1, '/v1/user/operations/G/sleepers/nightly/fire');
    expect(jsonDecode('${verbs.single.$2}'), {'supersede': false});
    expect(
      find.text(
        'Sleeper ci-failures was not run: it was edited since it was authorized',
      ),
      findsOneWidget,
    );
  });

  testWidgets('Run now on a standing Sleeper with a Run in flight asks first', (
    tester,
  ) async {
    final verbs = <(String, Object?)>[];
    final board = await signedIn(
      <Uri>[],
      actions: const ['mission.read', 'mission.control'],
      verbs: verbs,
      sleepers: [sleeper('tidy', standing: true, last: window('claimed'))],
    );
    addTearDown(board.dispose);
    await open(tester, board);

    await tester.tap(find.text('Run now').first);
    await tester.pumpAndSettle();
    expect(verbs, isEmpty, reason: 'nothing is sent before it is confirmed');
    expect(find.text('Supersede and run now'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(verbs, isEmpty);

    await tester.tap(find.text('Run now').first);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Supersede and run now'));
    await tester.pumpAndSettle();
    expect(jsonDecode('${verbs.single.$2}'), {'supersede': true});
  });

  testWidgets('a Sleeper whose pinned Agent does not qualify says why', (
    tester,
  ) async {
    const problem =
        'its pin is unqualified: Agent 007 does not hold role intake (it holds: review)';
    final board = await signedIn(
      <Uri>[],
      sleepers: [
        sleeper('pinned', authorization: 'waiting', pinProblem: problem),
        sleeper('free', authorization: 'waiting'),
      ],
    );
    addTearDown(board.dispose);
    await open(tester, board);

    expect(find.text('It cannot be placed: $problem'), findsOneWidget);
    expect(find.textContaining('It cannot be placed'), findsOneWidget);
    expect(
      SleeperSummary.fromJson({'name': 'x', 'pin_problem': problem}).pinProblem,
      problem,
    );
    expect(SleeperSummary.fromJson({'name': 'x'}).pinProblem, isNull);
  });

  testWidgets('a Sleeper names its loadouts and says when they are refused', (
    tester,
  ) async {
    const problem =
        'its loadouts are refused: role "maintenance" does not accept the loadout "wide"';
    final board = await signedIn(
      <Uri>[],
      sleepers: [
        sleeper(
          'equipped',
          loadouts: ['review-tools', 'wide'],
          loadoutProblem: problem,
        ),
        sleeper('plain'),
      ],
    );
    addTearDown(board.dispose);
    await open(tester, board);

    expect(find.text('Loadouts: review-tools, wide'), findsOneWidget);
    expect(find.text('Its loadouts cannot be given: $problem'), findsOneWidget);
    expect(find.textContaining('Loadouts:'), findsOneWidget);
    final read = SleeperSummary.fromJson({
      'name': 'x',
      'loadouts': ['a', 'b'],
      'loadout_problem': problem,
    });
    expect(read.loadouts, ['a', 'b']);
    expect(read.loadoutProblem, problem);
    expect(SleeperSummary.fromJson({'name': 'x'}).loadouts, isEmpty);
    expect(SleeperSummary.fromJson({'name': 'x'}).loadoutProblem, isNull);
  });

  testWidgets('a queued window says why no Station has taken it', (
    tester,
  ) async {
    const why = 'no place can take it: Agent 007: handler x is not available';
    final board = await signedIn(
      <Uri>[],
      sleepers: [
        sleeper('stuck', last: window('new', reason: why)),
        sleeper('ended', last: window('failed', reason: 'it broke')),
      ],
    );
    addTearDown(board.dispose);
    await open(tester, board);

    expect(
      find.textContaining('No Station has taken it: $why'),
      findsOneWidget,
    );
    expect(find.textContaining('it broke'), findsOneWidget);
    expect(find.textContaining('No Station has taken it'), findsOneWidget);
  });

  testWidgets('a Sleeper whose standing Mission was deleted says so and is given a new one after a '
      'confirmation', (tester) async {
    final verbs = <(String, Object?)>[];
    final board = await signedIn(
      <Uri>[],
      actions: const ['mission.read', 'mission.control'],
      verbs: verbs,
      sleepers: [
        sleeper('tidy', standing: true, deletedMission: 'G-tidy-1'),
        sleeper('plain', standing: true),
      ],
    );
    addTearDown(board.dispose);
    await open(tester, board);

    expect(
      find.textContaining('Its standing Mission G-tidy-1 was deleted'),
      findsOneWidget,
    );
    expect(find.text('Start a new Mission'), findsOneWidget);
    await tester.tap(find.text('Start a new Mission'));
    await tester.pumpAndSettle();
    expect(verbs, isEmpty, reason: 'nothing is sent before it is confirmed');
    await tester.tap(find.widgetWithText(FilledButton, 'Start a new Mission'));
    await tester.pumpAndSettle();
    expect(verbs.single.$1, '/v1/user/operations/G/sleepers/tidy/renew');
    expect(SleeperSummary.fromJson({'name': 'x'}).deletedMission, isNull);
  });

  testWidgets('a Sleeper that sweeps a Source says which', (tester) async {
    final board = await signedIn(
      <Uri>[],
      sleepers: [
        sleeper('sweeping', sweep: 'tracker'),
        sleeper('plain'),
      ],
    );
    addTearDown(board.dispose);
    await open(tester, board);

    expect(find.textContaining('Sweeps tracker:'), findsOneWidget);
    expect(find.textContaining('Sweeps '), findsOneWidget);
    expect(
      SleeperSummary.fromJson({'name': 'x', 'sweep': 'tracker'}).sweep,
      'tracker',
    );
    expect(SleeperSummary.fromJson({'name': 'x'}).sweep, isNull);
  });

  testWidgets('Authorize shows the 422 reason the gateway refused with', (
    tester,
  ) async {
    const reason =
        'sleeper pinned its pin is unqualified: Agent 007 does not hold role intake (it holds: review)';
    final verbs = <(String, Object?)>[];
    final board = await signedIn(
      <Uri>[],
      actions: const ['mission.read', 'mission.control'],
      verbs: verbs,
      sleepers: [sleeper('pinned', authorization: 'waiting')],
      refuse: reason,
      refuseStatus: 422,
    );
    addTearDown(board.dispose);
    await open(tester, board);

    await tester.tap(find.text('Authorize').first);
    await tester.pumpAndSettle();
    expect(verbs.single.$1, '/v1/user/operations/G/sleepers/pinned/authorize');
    expect(find.text(reason), findsOneWidget);
  });
}
