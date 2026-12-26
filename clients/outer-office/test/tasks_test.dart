import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/attention_summary.dart';

import 'address_bar_test.dart' show FakeBar, keepAddress;
import 'attention_fake.dart';
import 'routes_test.dart' show locations;
import 'shell_navigation.dart';
import 'work_views_test.dart' show openAt;

Map<String, Object?> _proposal(
  String id, {
  String digest = 'digest-1',
  String summary = 'Queue a Mission in Operation G',
  bool rechecked = true,
  bool exposed = true,
  String status = 'pending',
  double expiresAt = 1_900_086_400,
  Map<String, Object?> origin = const {'kind': 'key', 'id': 'key-1'},
  Object? body = const {'title': 'Look at the build'},
  bool sendRechecked = true,
}) => {
  'id': id,
  'origin': origin,
  'card': {
    'id': id,
    'tool': 'propose_mission',
    'summary': summary,
    'request': {
      'method': 'POST',
      'path': '/v1/user/operations/G/missions',
      'body': body,
    },
    'needs': {'action': 'mission.create', 'on': 'operation:G'},
    'status': status,
  },
  'exposed': exposed,
  'status': status,
  'digest': digest,
  if (sendRechecked) 'rechecked': rechecked,
  'created_at': 1_900_000_000.0,
  'expires_at': expiresAt,
};

Map<String, Object?> _queued(String id, String via) => {
  'mission': {
    'operation_id': 'G',
    'mission_id': id,
    'handle': id,
    'runs': <Object?>[],
    'history': <Object?>[],
    'pending': {'state': 'queued', 'kind': 'queued', 'failures': 0},
  },
  'state': 'queued',
  'updated': 1_900_000_000.0,
  'via': via,
};

/// A gateway that serves the Tasks page and the Missions list, keeping every request.
class FakeTasksGateway {
  final requests = <http.Request>[];
  List<Map<String, Object?>> queued = [
    _queued('mission-from-her', 'moneypenny'),
    _queued('mission-from-outside', 'assistant'),
  ];
  List<Map<String, Object?>> waiting = [
    attentionEntry(
      id: 'green_ink:G:ink-1',
      kind: 'green_ink',
      title: 'Agent 007 waits for green ink in Operation G',
      route: {'page': 'green_ink', 'operation_id': 'G'},
      scope: 'operation:G',
    ),
  ];
  List<Map<String, Object?>> proposals = [_proposal('p-1')];

  /// Whether /v1/user/tasks says it read every source.
  bool sendComplete = true;

  /// The status `GET /v1/missions` answers with.
  int missionsStatus = 200;

  /// What the next Confirm answers.
  Map<String, Object?>? confirmAnswer;

  http.Response _json(Object? body, [int status = 200]) => http.Response(
    jsonEncode(body),
    status,
    headers: {'content-type': 'application/json'},
  );

  Future<http.Response> handle(http.Request request) async {
    requests.add(request);
    final path = request.url.path;
    if (path == '/v1/user/tasks') {
      return _json({
        'checked_at': 1_900_000_000.0,
        'queued': queued,
        'queued_omitted': 0,
        'waiting': waiting,
        'waiting_omitted': 0,
        'coverage': <Object?>[],
        if (sendComplete) 'complete': true,
      });
    }
    if (path == '/v1/user/assistant/proposals' && request.method == 'GET') {
      return _json(proposals);
    }
    if (path.startsWith('/v1/user/assistant/proposals/')) {
      if (request.method == 'DELETE') {
        proposals = [];
        return _json({'id': path.split('/').last});
      }
      if (confirmAnswer?['status'] == 'done') proposals = [];
      return _json(confirmAnswer);
    }
    if (path == '/v1/user/keys') {
      return _json([
        {
          'id': 'key-1',
          'name': 'morning-helper',
          'scopes': ['assistant.external@config:assistant'],
          'created_at': 1_900_000_000.0,
        },
      ]);
    }
    if (path == '/v1/missions') {
      if (missionsStatus != 200) return _json({'error': 'no'}, missionsStatus);
      final via = request.url.queryParameters['via'];
      return _json([
        for (final task in queued)
          if (via == null || task['via'] == via) task['mission'],
      ]);
    }
    return http.Response('[]', 404);
  }

  http.Request? last(String method, String suffix) => requests
      .where((r) => r.method == method && r.url.path.endsWith(suffix))
      .lastOrNull;
}

MissionBoard tasksBoard(FakeTasksGateway gateway) {
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    pollInterval: null,
    client: MockClient(gateway.handle),
  );
  board.accessToken = 'user-token';
  board.loading = false;
  board.userSession = const UserSessionSummary(
    personId: 'ana',
    name: 'ana',
    displayName: null,
    groups: [],
    expiresAt: 1_900_000_000,
    operations: [
      UserOperationAccess(
        operationId: 'G',
        actions: ['mission.read', 'mission.create'],
      ),
    ],
  );
  return board;
}

void main() {
  testWidgets('the Tasks page lists what was queued and what waits on you', (
    tester,
  ) async {
    final gateway = FakeTasksGateway();
    final board = tasksBoard(gateway);
    addTearDown(board.dispose);
    await openAt(tester, board, '/tasks', size: const Size(1400, 2400));

    expect(find.text('QUEUED FOR YOU'), findsOneWidget);
    expect(find.text('Mission mission-from-her'), findsOneWidget);
    expect(find.text('Mission mission-from-outside'), findsOneWidget);
    expect(find.text('Moneypenny'), findsOneWidget);
    expect(find.text('An assistant outside AI6'), findsOneWidget);

    expect(find.text('WAITING ON YOU'), findsOneWidget);
    expect(
      find.textContaining('Agent 007 waits for green ink'),
      findsOneWidget,
    );
    expect(
      find.text('Proposed by your assistant, outside AI6'),
      findsOneWidget,
    );
    expect(find.text('Queue a Mission in Operation G'), findsOneWidget);
    expect(find.byKey(const ValueKey('proposal-exposed')), findsOneWidget);
    expect(find.byKey(const ValueKey('proposal-not-rechecked')), findsNothing);
    expect(find.textContaining('Expires'), findsWidgets);
  });

  testWidgets('the page says what it is for once, in its header', (
    tester,
  ) async {
    final board = tasksBoard(FakeTasksGateway());
    addTearDown(board.dispose);
    await openAt(tester, board, '/tasks', size: const Size(1400, 2400));

    expect(
      find.textContaining('Missions Moneypenny or'),
      findsOneWidget,
      reason: 'the header says it; the page does not say it again',
    );
    expect(find.byKey(const ValueKey('tasks-refresh')), findsOneWidget);
  });

  testWidgets('a card that is not re-checked at Confirm says so', (
    tester,
  ) async {
    final gateway = FakeTasksGateway()
      ..proposals = [_proposal('p-9', rechecked: false)];
    final board = tasksBoard(gateway);
    addTearDown(board.dispose);
    await openAt(tester, board, '/tasks', size: const Size(1400, 2400));
    expect(find.text('Not re-checked at Confirm'), findsOneWidget);
  });

  testWidgets(
    'Confirm names the digest shown, and a changed card replaces it',
    (tester) async {
      final gateway = FakeTasksGateway()
        ..confirmAnswer = {
          'status': 'changed',
          'proposal': _proposal(
            'p-1',
            digest: 'digest-2',
            summary: 'Queue a Mission in Operation G, now with a new brief',
          ),
          'result':
              'What confirming does is not what the card showed any more.',
        };
      final board = tasksBoard(gateway);
      addTearDown(board.dispose);
      await openAt(tester, board, '/tasks', size: const Size(1400, 2400));

      await tester.tap(find.byKey(const ValueKey('proposal-confirm')));
      await tester.pumpAndSettle();

      final first = gateway.last('POST', '/p-1/confirm')!;
      expect(jsonDecode(first.body), {'digest': 'digest-1'});
      expect(
        find.text('Queue a Mission in Operation G, now with a new brief'),
        findsOneWidget,
      );
      expect(
        find.textContaining('not what the card showed any more'),
        findsOneWidget,
      );

      // Nothing ran: the next Confirm applies the card now shown, so it names its digest.
      gateway.confirmAnswer = {
        'status': 'done',
        'proposal': _proposal('p-1', digest: 'digest-2'),
      };
      await tester.tap(find.byKey(const ValueKey('proposal-confirm')));
      await tester.pumpAndSettle();
      final second = gateway.last('POST', '/p-1/confirm')!;
      expect(jsonDecode(second.body), {'digest': 'digest-2'});
      expect(find.byKey(const ValueKey('proposal-p-1')), findsNothing);
    },
  );

  Future<MissionBoard> confirmedWithPassword(WidgetTester tester) async {
    final gateway = FakeTasksGateway()
      ..confirmAnswer = {
        'status': 'done',
        'proposal': _proposal('p-1'),
        'secret': 'new-password-xyz',
      };
    final board = tasksBoard(gateway);
    addTearDown(board.dispose);
    await openAt(tester, board, '/tasks', size: const Size(1400, 2400));
    await tester.tap(find.byKey(const ValueKey('proposal-confirm')));
    await tester.pumpAndSettle();
    return board;
  }

  testWidgets('a password a Confirm answered is shown once, in a dialog, and '
      'Done forgets it', (tester) async {
    final semantics = tester.ensureSemantics();
    await confirmedWithPassword(tester);
    expect(find.text('New password'), findsOneWidget);
    expect(find.text('new-password-xyz'), findsOneWidget);

    await tester.tap(find.text('Done'));
    await tester.pumpAndSettle();
    expectForgotten(tester, 'new-password-xyz');
    expect(find.text('New password'), findsNothing);

    await openPage(tester, 'Reports');
    await openPage(tester, 'Tasks');
    expectForgotten(tester, 'new-password-xyz');
    semantics.dispose();
  });

  testWidgets('a password a Confirm answered is gone when somebody signs out', (
    tester,
  ) async {
    final semantics = tester.ensureSemantics();
    final board = await confirmedWithPassword(tester);
    expect(find.text('new-password-xyz'), findsOneWidget);

    await board.logout();
    await tester.pumpAndSettle();
    expectForgotten(tester, 'new-password-xyz');
    semantics.dispose();
  });

  testWidgets('a password a Confirm answered is gone when the address '
      'changes', (tester) async {
    final semantics = tester.ensureSemantics();
    final bar = FakeBar('/tasks');
    keepAddress(bar);
    tester.view.physicalSize = const Size(1400, 2400);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final gateway = FakeTasksGateway()
      ..confirmAnswer = {
        'status': 'done',
        'proposal': _proposal('p-1'),
        'secret': 'new-password-xyz',
      };
    final board = tasksBoard(gateway);
    addTearDown(board.dispose);
    await tester.pumpWidget(
      OuterOfficeApp(board: board, desktopWindows: false),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('proposal-confirm')));
    await tester.pumpAndSettle();
    expect(find.text('new-password-xyz'), findsOneWidget);

    bar.type('/reports');
    await tester.pumpAndSettle();
    expectForgotten(tester, 'new-password-xyz');
    semantics.dispose();
  });

  testWidgets('Cancel sends DELETE and the card goes', (tester) async {
    final gateway = FakeTasksGateway();
    final board = tasksBoard(gateway);
    addTearDown(board.dispose);
    await openAt(tester, board, '/tasks', size: const Size(1400, 2400));
    await tester.tap(find.byKey(const ValueKey('proposal-cancel')));
    await tester.pumpAndSettle();
    expect(gateway.last('DELETE', '/p-1'), isNotNull);
    expect(find.byKey(const ValueKey('proposal-p-1')), findsNothing);
  });

  testWidgets('an expired card cannot be confirmed', (tester) async {
    final gateway = FakeTasksGateway()
      ..proposals = [_proposal('p-2', status: 'expired')];
    final board = tasksBoard(gateway);
    addTearDown(board.dispose);
    await openAt(tester, board, '/tasks', size: const Size(1400, 2400));
    expect(find.byKey(const ValueKey('proposal-expired')), findsOneWidget);
    final confirm = tester.widget<FilledButton>(
      find.byKey(const ValueKey('proposal-confirm')),
    );
    expect(confirm.onPressed, isNull);
  });

  testWidgets('the bell item of an assistant proposal opens Tasks', (
    tester,
  ) async {
    final gateway = FakeTasksGateway();
    final board = tasksBoard(gateway);
    addTearDown(board.dispose);
    board.attention = AttentionSummary.fromJson(
      attentionBody(
        items: [
          attentionEntry(
            id: 'assistant_proposal:p-1',
            kind: 'assistant_proposal',
            title: 'An assistant outside AI6 proposes: Queue a Mission',
            route: {'page': 'tasks'},
            scope: 'person',
          ),
        ],
      ),
    );
    final reported = await openAt(
      tester,
      board,
      '/',
      size: const Size(1400, 2400),
    );
    await tester.tap(find.byTooltip('Needs a person: 1'));
    await tester.pumpAndSettle();
    await tester.tap(
      find.descendant(
        of: find.byType(MenuItemButton),
        matching: find.textContaining('An assistant outside AI6 proposes'),
      ),
    );
    await tester.pumpAndSettle();
    expect(locations(reported).last.$1, '/tasks');
    expect(find.text('QUEUED FOR YOU'), findsOneWidget);
  });

  testWidgets('the preview shows sample tasks, proposals and a bell item', (
    tester,
  ) async {
    final board = MissionBoard(
      apiOrigin: Uri.parse('https://oo.example'),
      demo: true,
      pollInterval: null,
    );
    addTearDown(board.dispose);
    await openAt(tester, board, '/tasks', size: const Size(1400, 2400));
    expect(find.text('Mission flaky-login-test'), findsOneWidget);
    expect(find.text('Mission api-docs'), findsOneWidget);
    expect(
      find.text('Proposed by your assistant, outside AI6'),
      findsNWidgets(2),
    );
    expect(find.text('Not re-checked at Confirm'), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('proposal-cancel')).first);
    await tester.pumpAndSettle();
    expect(
      find.text('Proposed by your assistant, outside AI6'),
      findsOneWidget,
    );
    expect(
      board.attention!.items.any((item) => item.kind == 'assistant_proposal'),
      isTrue,
    );
  });

  testWidgets('a long request body shows how much is hidden, and Confirm waits '
      'until it is opened', (tester) async {
    final gateway = FakeTasksGateway()
      ..proposals = [
        _proposal(
          'p-long',
          body: {
            'lines': [for (var i = 0; i < 40; i++) 'line-$i'],
          },
        ),
      ];
    final board = tasksBoard(gateway);
    addTearDown(board.dispose);
    await openAt(tester, board, '/tasks', size: const Size(1400, 2400));

    expect(find.byKey(const ValueKey('proposal-more')), findsOneWidget);
    expect(find.textContaining('more lines'), findsOneWidget);
    expect(find.textContaining('line-39'), findsNothing);
    expect(
      tester
          .widget<FilledButton>(find.byKey(const ValueKey('proposal-confirm')))
          .onPressed,
      isNull,
    );

    await tester.tap(find.byKey(const ValueKey('proposal-more')));
    await tester.pumpAndSettle();
    expect(find.textContaining('line-39'), findsOneWidget);
    expect(find.byKey(const ValueKey('proposal-more')), findsNothing);
    expect(
      tester
          .widget<FilledButton>(find.byKey(const ValueKey('proposal-confirm')))
          .onPressed,
      isNotNull,
    );
  });

  testWidgets('a card says which key or session proposed it', (tester) async {
    final gateway = FakeTasksGateway()
      ..proposals = [
        _proposal('p-key'),
        _proposal(
          'p-session',
          origin: const {'kind': 'session', 'id': 'sess-7'},
        ),
      ];
    final board = tasksBoard(gateway);
    addTearDown(board.dispose);
    await openAt(tester, board, '/tasks', size: const Size(1400, 2400));
    expect(
      find.text('Proposed through the key "morning-helper" (key-1).'),
      findsOneWidget,
    );
    expect(
      find.text('Proposed through a session token (sess-7).'),
      findsOneWidget,
    );
  });

  testWidgets('what the gateway leaves unsaid is not taken as checked', (
    tester,
  ) async {
    final gateway = FakeTasksGateway()
      ..sendComplete = false
      ..waiting = []
      ..proposals = [_proposal('p-bare', sendRechecked: false)];
    final board = tasksBoard(gateway);
    addTearDown(board.dispose);
    await openAt(tester, board, '/tasks', size: const Size(1400, 2400));
    expect(find.text('Not re-checked at Confirm'), findsOneWidget);

    gateway.proposals = [];
    await tester.tap(find.byKey(const ValueKey('tasks-refresh')));
    await tester.pumpAndSettle();
    expect(
      find.textContaining('some sources could not be read'),
      findsOneWidget,
    );
    expect(find.text('Nothing waits on you.'), findsNothing);
  });
}
