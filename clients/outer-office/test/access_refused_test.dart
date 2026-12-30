// What a person may no longer see is not kept or shown after the gateway refuses them.
import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/missions_board.dart'
    show RunWindow, openRunWindow;
import 'package:outer_office/shell/operation_names.dart';
import 'package:outer_office/shell/oo_freshness.dart';
import 'package:outer_office/widgets/oo_principals.dart';

import 'states_test.dart' show Gateway, openAt, refresh, signedIn;

const _refused = 'Your account has no access.';

/// Answers a path that ends with [slow] only once [gate] completes, as a slow link does.
class _SlowGateway extends Gateway {
  String? slow;
  var gate = Completer<void>();

  @override
  Future<http.Response> handle(http.Request request) async {
    final held = slow;
    if (held != null && request.url.path.endsWith(held)) await gate.future;
    return super.handle(request);
  }
}

/// A person of two Operations, whose held briefs, proposals and green ink each answer as
/// [status] says for that Operation.
class _TwoOperations extends Gateway {
  static const alpha = 'operation-alpha', bravo = 'operation-bravo';
  final status = {alpha: 200, bravo: 200};

  static final _list = RegExp(
    r'/operations/([\w-]+)/(held-briefs|mission-proposals|green-ink)$',
  );

  Map<String, Object?> _row(String list, String operation) => switch (list) {
    'held-briefs' => {
      'key': 'held-$operation',
      'operation': operation,
      'brief': {'title': 'Held', 'body': ''},
      'vetting': {'findings': <Object>[]},
      'held_at': 1.0,
    },
    'mission-proposals' => {
      'id': 'proposal-$operation',
      'operation_id': operation,
      'parent_mission_id': 'mission-007',
      'proposer_agent_id': '007',
      'proposer_run_id': 'run-1',
      'brief': {'title': 'Proposed'},
      'created_at': 1.0,
    },
    _ => {
      'id': 'green-$operation',
      'operation': operation,
      'mission': 'mission-007',
      'run': 'run-9',
      'agent': '007',
      'scope': {'kind': 'push', 'target': 'origin:refs/heads/main'},
      'reason': '',
      'requested_at': 1.0,
      'expires_at': 2.0,
    },
  };

  @override
  Future<http.Response> handle(http.Request request) async {
    final path = request.url.path;
    if (_list.firstMatch(path) case final match?) {
      final operation = match[1]!;
      return status[operation] == 200
          ? http.Response(jsonEncode([_row(match[2]!, operation)]), 200)
          : http.Response('', status[operation]!);
    }
    final response = await super.handle(request);
    if (path != '/v1/user/profile') return response;
    final profile = jsonDecode(response.body) as Map<String, dynamic>;
    final first = (profile['operations'] as List).single as Map;
    profile['operations'] = [
      first,
      {...first, 'operation_id': bravo},
    ];
    return http.Response(jsonEncode(profile), 200);
  }
}

/// Everything the board holds that was read for the person.
void _holdsNothing(MissionBoard board) {
  expect(board.userSession, isNull);
  expect(OperationNames.known, isEmpty);
  expect(board.runs, isEmpty);
  expect(board.missionPending, isEmpty);
  expect(board.stationBoard.stations, isEmpty);
  expect(board.heldBriefs, isEmpty);
  expect(board.missionProposals, isEmpty);
  expect(board.greenInkRequests, isEmpty);
  expect(board.auditEntries, isEmpty);
  expect(board.attention, isNull);
  expect(board.principals.labelOf('operator-007'), isNull);
  for (final source in BoardSource.values) {
    expect(board.lastUpdated(source), isNull, reason: source.name);
  }
}

void _nothingShown() {
  for (final text in [
    'run-1',
    'mission-007',
    'Fix the login page',
    'operation-alpha',
    'Harbor',
  ]) {
    expect(
      find.textContaining(text, findRichText: true),
      findsNothing,
      reason: text,
    );
  }
}

void main() {
  testWidgets('200, then 403, then 503 on the profile shows nothing of the '
      'first answer', (tester) async {
    final gateway = Gateway()..operationName = 'Harbor';
    final board = await signedIn(gateway);
    board.principals.learn([
      const OoPerson(id: 'operator-007', label: 'Operator Seven'),
    ]);
    await openAt(tester, board, '/');
    expect(find.textContaining('Harbor'), findsWidgets);
    expect(board.runs, isNotEmpty);
    expect(board.stationBoard.stations, isNotEmpty);
    expect(board.greenInkRequests, isNotEmpty);

    // The other routes still answer 200: what they say is not taken in either.
    gateway.profileStatus = 403;
    await refresh(tester, board);
    expect(board.accessToken, isNotNull, reason: 'the sign-in stands');
    expect(find.text(_refused), findsOneWidget);
    _holdsNothing(board);
    _nothingShown();

    gateway.profileStatus = 503;
    await refresh(tester, board);
    expect(find.text(_refused), findsOneWidget);
    for (final source in BoardSource.values) {
      expect(
        board.freshness(source),
        OoFreshness.noAccess,
        reason: source.name,
      );
    }
    _holdsNothing(board);
    _nothingShown();

    // And nothing at all answers.
    gateway.down = true;
    await refresh(tester, board);
    expect(find.text(_refused), findsOneWidget);
    _nothingShown();

    gateway
      ..down = false
      ..profileStatus = 200;
    await tester.tap(find.text('Try again'));
    await tester.pumpAndSettle();
    expect(find.text(_refused), findsNothing);
    expect(find.textContaining('Harbor'), findsWidgets);
    expect(board.runs, isNotEmpty);
    expect(board.stationBoard.stations, isNotEmpty);
    expect(board.greenInkRequests, isNotEmpty);
    expect(board.freshness(BoardSource.greenInk), OoFreshness.live);
  });

  testWidgets('a 503 with no refusal keeps the last answer, as stale', (
    tester,
  ) async {
    final gateway = Gateway()..operationName = 'Harbor';
    final board = await signedIn(gateway);
    gateway.profileStatus = 503;
    await board.refresh();
    expect(board.userSession, isNotNull);
    expect(board.freshness(BoardSource.profile), OoFreshness.stale);
    expect(board.accessRefused, isFalse);
    expect(board.runs, isNotEmpty);
  });

  for (final (name, path, held) in [
    ('Runs', '/v1/board', (MissionBoard board) => board.runs),
    ('held briefs', '/held-briefs', (MissionBoard board) => board.heldBriefs),
  ]) {
    test('a 403 on the $name drops them, and a later failure brings none '
        'back', () async {
      final gateway = Gateway();
      final board = await signedIn(gateway);
      expect(held(board), isNotEmpty);
      final source = path == '/v1/board'
          ? BoardSource.board
          : BoardSource.heldBriefs;
      void answer(int status) => path == '/v1/board'
          ? gateway.boardStatus = status
          : gateway.heldStatus = status;

      answer(403);
      await board.refresh();
      expect(held(board), isEmpty);
      expect(board.lastUpdated(source), isNull);

      answer(500);
      await board.refresh();
      expect(held(board), isEmpty);
      expect(board.freshness(source), OoFreshness.noAccess);
    });
  }

  test('an Operation that refuses loses its rows though every other read '
      'fails', () async {
    final clock = ooClock;
    var now = DateTime.utc(2026, 12, 29);
    ooClock = () => now;
    addTearDown(() => ooClock = clock);
    final gateway = _TwoOperations();
    final board = await signedIn(gateway);
    List<List<String>> held() => [
      [for (final row in board.heldBriefs) row.operationId],
      [for (final row in board.missionProposals) row.operationId],
      [for (final row in board.greenInkRequests) row.operationId],
    ];
    const both = [_TwoOperations.alpha, _TwoOperations.bravo];
    expect(held(), [both, both, both]);

    gateway.status[_TwoOperations.alpha] = 403;
    gateway.status[_TwoOperations.bravo] = 500;
    now = now.add(const Duration(hours: 1));
    await board.refresh();
    const kept = [_TwoOperations.bravo];
    expect(held(), [kept, kept, kept]);
    for (final source in [
      BoardSource.heldBriefs,
      BoardSource.proposals,
      BoardSource.greenInk,
    ]) {
      expect(board.freshness(source), OoFreshness.stale, reason: source.name);
    }
  });

  test(
    'a 401 beside a 403 ends the sign-in, and one after a refusal does too',
    () async {
      for (final refusedFirst in [false, true]) {
        final gateway = Gateway();
        final board = await signedIn(gateway);
        gateway.profileStatus = 403;
        if (refusedFirst) await board.refresh();
        gateway.boardStatus = 401;
        await board.refresh();
        expect(board.accessToken, isNull);
        expect(board.accessRefused, isFalse);
        expect(board.freshness(BoardSource.profile), OoFreshness.loading);
        _holdsNothing(board);
      }
    },
  );

  test(
    'a second account after a refused one holds nothing of the first',
    () async {
      final gateway = Gateway()..operationName = 'Harbor';
      final board = await signedIn(gateway);
      gateway.profileStatus = 403;
      await board.refresh();
      await board.logout();

      gateway
        ..personId = 'operator-008'
        ..operationName = null
        ..profileStatus = 200
        ..boardStatus = 500
        ..heldStatus = 500;
      await board.login('second', 'secret');
      expect(board.accessRefused, isFalse);
      expect(board.userSession?.personId, 'operator-008');
      expect(OperationNames.known, isEmpty);
      expect(board.runs, isEmpty);
      expect(board.heldBriefs, isEmpty);
    },
  );

  test('a sweep of the first account that ends after its sign-out is not '
      'kept', () async {
    final gateway = _SlowGateway();
    final board = await signedIn(gateway);
    gateway.slow = '/held-briefs';
    final read = board.refresh();
    await pumpEventQueue();
    await board.logout();
    gateway.gate.complete();
    await read;
    expect(board.heldBriefs, isEmpty);
    expect(board.freshness(BoardSource.heldBriefs), OoFreshness.loading);
  });

  test('a sweep that ends after a refusal is not kept', () async {
    final gateway = _SlowGateway();
    final board = await signedIn(gateway);
    gateway.slow = '/held-briefs';
    final read = board.refresh();
    await pumpEventQueue();
    gateway
      ..slow = null
      ..profileStatus = 403;
    await board.refresh();
    gateway.gate.complete();
    await read;
    expect(board.heldBriefs, isEmpty);
    expect(board.freshness(BoardSource.heldBriefs), OoFreshness.noAccess);
  });

  testWidgets('a dialog open over the refused data closes with it', (
    tester,
  ) async {
    final gateway = Gateway();
    final board = await signedIn(gateway);
    await openAt(tester, board, '/');
    unawaited(
      showDialog<void>(
        context: tester.element(find.text('Command overview')),
        builder: (_) => const AlertDialog(content: Text('Fix the login page')),
      ),
    );
    await tester.pumpAndSettle();
    gateway.profileStatus = 403;
    await refresh(tester, board);
    expect(find.byType(AlertDialog), findsNothing);
  });

  testWidgets('a Run\'s own window is emptied by a refusal', (tester) async {
    final gateway = Gateway();
    final board = await signedIn(gateway);
    await tester.pumpWidget(
      MaterialApp(
        home: RunWindow(run: board.runs.single, board: board),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Terminal'), findsOneWidget);
    gateway.profileStatus = 403;
    await board.refresh();
    await tester.pumpAndSettle();
    expect(find.text(_refused), findsOneWidget);
    expect(find.textContaining('mission-007'), findsNothing);
    expect(find.textContaining('run-1'), findsNothing);
    expect(find.text('Terminal'), findsNothing);
  });

  testWidgets('a Run\'s own window loses the Run ID from its title while the '
      'access is refused', (tester) async {
    final gateway = Gateway();
    final board = await signedIn(gateway);
    final titles = <String>[];
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (context) => TextButton(
            onPressed: () => openRunWindow(
              context,
              board.runs.single,
              board,
              open:
                  (
                    context, {
                    required size,
                    required title,
                    required retitle,
                    required builder,
                  }) {
                    void take() => titles.add(title());
                    take();
                    retitle.addListener(take);
                    addTearDown(() => retitle.removeListener(take));
                  },
            ),
            child: const Text('Open'),
          ),
        ),
      ),
    );
    await tester.tap(find.text('Open'));
    expect(titles.single, 'Run run-1 | Outer Office');

    gateway.profileStatus = 403;
    await board.refresh();
    expect(titles.last, 'Run | Outer Office');

    gateway.profileStatus = 200;
    await board.refresh();
    await tester.pumpAndSettle();
    expect(titles.last, 'Run run-1 | Outer Office');
  });

  test('a name looked up before a refusal is not added after it', () async {
    final answer = Completer<List<OoPerson>>();
    final principals = OoPrincipals(
      lookup: (_) => answer.future,
      search: (_) async => const OoPrincipalHits(),
    );
    principals.want(['ana']);
    await pumpEventQueue();
    principals.forget();
    answer.complete([const OoPerson(id: 'ana', label: 'Ana')]);
    await pumpEventQueue();
    expect(principals.labelOf('ana'), isNull);
  });
}
