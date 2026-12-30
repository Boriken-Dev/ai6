import 'dart:convert';
import 'dart:ui' show Size;

import 'tab_finders.dart';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart'
    show
        AlertDialog,
        Card,
        Dialog,
        Key,
        MaterialApp,
        Scaffold,
        SizedBox,
        TextField,
        ValueKey;
import 'package:outer_office/green_ink/green_ink_page.dart';
import 'package:outer_office/green_ink/note_limit.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/routes/oo_route.dart';
import 'package:outer_office/settings/oo_config.dart' show OoConfig;
import 'package:outer_office/shell/oo_freshness.dart' show ooClock;
import 'package:outer_office/shell/oo_link.dart' show OoLink;
import 'package:outer_office/shell/oo_shell.dart' show OoPage;

import 'shell_navigation.dart';

const requestId = 'green-ink-0123';
const classId = 'class-77';

Map<String, Object?> pendingRequest() => {
  'id': requestId,
  'operation': 'G',
  'mission': 'mission-007',
  'run': 'provider-id-007',
  'agent': '007',
  'scope': {'kind': 'push', 'target': 'origin:refs/heads/main'},
  'reason': 'The release branch passed review.',
  'requested_at': 1_798_000_000.0,
  'expires_at': 1_798_086_400.0,
};

Map<String, Object?> classAuthorization({Map<String, Object?>? revoked}) => {
  'id': classId,
  'operation': 'G',
  'kinds': ['push'],
  'target_pattern': 'origin:refs/heads/ai6/*',
  'agents': ['007'],
  'roles': <String>[],
  'clearance_min': 'field',
  'max_uses': 3,
  'uses': 1,
  'expires_at': 4_000_000_000.0,
  'signer': 'operator-m',
  'created_at': 1_798_000_000.0,
  'revoked': ?revoked,
};

/// A gateway with one request waiting for green ink in Operation G and one class
/// authorisation; every request is kept in [requests].
/// An answer in UTF-8, as the gateway's are: a request may hold any character.
http.Response _utf8(Object? body) => http.Response.bytes(
  utf8.encode(jsonEncode(body)),
  200,
  headers: {'content-type': 'application/json; charset=utf-8'},
);

class FakeGreenInk {
  final requests = <http.Request>[];
  Map<String, Object?>? customRequest;
  bool decided = false;
  bool revoked = false;
  bool rearmed = false;

  /// Fields the expired row carries beside the request, such as `notified_at`.
  Map<String, Object?> expiredRow = const {};

  /// How many expired rows the Operation holds, each the same request.
  int expiredRows = 1;

  /// Whether the Operation holds a rejected request and no expired one.
  bool rejection = false;

  /// Operations whose routes answer 503.
  final failing = <String>{};

  /// Whether the rejected list answers 503 while the others answer.
  bool rejectedDown = false;

  /// When set, a decision is refused with this status and body (a 409 naming the revision that
  /// waits), and nothing is recorded.
  http.Response Function()? refuseDecision;

  /// Whether a decision gets no answer at all.
  bool silent = false;

  /// Whether the board's read gets no usable answer: the gateway is unreachable.
  bool down = false;

  Map<String, Object?> _current() => customRequest ?? pendingRequest();

  /// The `x-ai6-unreadable` a list answers with, by the end of its path.
  final unreadable = <String, String>{};

  http.Response answer(http.Request request) {
    final response = _answer(request);
    for (final MapEntry(key: end, value: notice) in unreadable.entries) {
      if (request.url.path.endsWith(end)) {
        return http.Response.bytes(
          response.bodyBytes,
          response.statusCode,
          headers: {...response.headers, 'x-ai6-unreadable': notice},
        );
      }
    }
    return response;
  }

  http.Response _answer(http.Request request) {
    final path = request.url.path;
    if (failing.contains(request.url.pathSegments[3])) {
      return http.Response('{"error":"down"}', 503);
    }
    if (path.endsWith('/green-ink')) {
      return _utf8(decided ? [] : [_current()]);
    }
    if (path.endsWith('/green-ink/questions')) {
      final current = _current();
      final list = (!decided && current['question'] == true)
          ? [current]
          : const <Object>[];
      return _utf8(list);
    }
    if (path.endsWith('/green-ink/sources')) {
      return http.Response(jsonEncode(const <Object>[]), 200);
    }
    if (path.endsWith('/green-ink/rejected')) {
      if (rejectedDown) return http.Response('{"error":"down"}', 503);
      return http.Response(
        jsonEncode(
          rejection && !rearmed
              ? [
                  {
                    'request': _current(),
                    'decision': 'rejected',
                    'signer': 'operator-007',
                    'at': 1_798_086_400.0,
                    'note': 'no such tag',
                  },
                ]
              : [],
        ),
        200,
      );
    }
    if (path.endsWith('/green-ink/expired')) {
      return http.Response(
        jsonEncode(
          rearmed || rejection
              ? []
              : [
                  for (var row = 0; row < expiredRows; row++)
                    {
                      'request': _current(),
                      'decision': 'expired',
                      'signer': 'expiry',
                      'at': 1_798_086_400.0,
                      ...expiredRow,
                    },
                ],
        ),
        200,
      );
    }
    if (path.endsWith('/rearm')) {
      rearmed = true;
      return http.Response(jsonEncode(_current()), 200);
    }
    if (path.endsWith('/rework')) {
      final body = jsonDecode(request.body) as Map<String, dynamic>;
      final updated = Map<String, Object?>.from(_current())
        ..['awaiting'] = 'agent'
        ..['thread'] = [
          ...(_current()['thread'] as List<dynamic>? ?? const []),
          {
            'at': 1_798_000_100.0,
            'by': 'operator-007',
            'kind': 'rework',
            'text': body['note'],
            'revision': _current()['revision'] ?? 1,
          },
        ];
      customRequest = updated;
      return http.Response(jsonEncode(updated), 200);
    }
    if (path.endsWith('/say')) {
      final body = jsonDecode(request.body) as Map<String, dynamic>;
      final updated = Map<String, Object?>.from(_current())
        ..['awaiting'] = 'agent'
        ..['thread'] = [
          ...(_current()['thread'] as List<dynamic>? ?? const []),
          {
            'at': 1_798_000_200.0,
            'by': 'operator-007',
            'kind': 'say',
            'text': body['text'],
            'revision': _current()['revision'] ?? 1,
          },
        ];
      customRequest = updated;
      return http.Response(jsonEncode(updated), 200);
    }
    if (path.endsWith('/approve') ||
        path.endsWith('/reject') ||
        path.endsWith('/answer')) {
      if (silent) throw http.ClientException('connection lost');
      final refused = refuseDecision;
      if (refused != null) return refused();
      decided = true;
      return http.Response(jsonEncode({}), 200);
    }
    if (path.endsWith('/class-authorizations')) {
      return http.Response(
        jsonEncode([
          classAuthorization(
            revoked: revoked ? {'by': 'operator-007', 'at': 1.0} : null,
          ),
        ]),
        200,
      );
    }
    if (request.method == 'DELETE') {
      revoked = true;
      return http.Response(jsonEncode(classAuthorization()), 200);
    }
    throw StateError('unexpected request to $path');
  }
}

Future<MissionBoard> signedIn(
  FakeGreenInk gateway, {
  List<String> actions = const [
    'mission.read',
    'approval.decide',
    'approval.class',
  ],
  List<String> operations = const ['G'],
  OoConfig? deploymentConfig,
}) async {
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    pollInterval: null,
    deploymentConfig: deploymentConfig,
    client: MockClient((request) async {
      gateway.requests.add(request);
      final path = request.url.path;
      if (gateway.down && path == '/v1/board') {
        return http.Response('{"error":"down"}', 503);
      }
      if (path == '/v1/auth/login') {
        return http.Response(jsonEncode({'token': 'user-token'}), 201);
      }
      expect(request.headers['authorization'], 'Bearer user-token');
      if (path.startsWith('/v1/user/operations/')) {
        return gateway.answer(request);
      }
      return http.Response(switch (path) {
        '/v1/board' => jsonEncode([
          {
            'operation_id': 'G',
            'mission_id': 'mission-007',
            'run_id': 'provider-id-007',
            'state': 'blocked',
            'reason': 'green-ink',
            'attention': 'needs_person',
            'sequence': 3,
            'updated_at': 100.0,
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
            for (final operation in operations)
              {'operation_id': operation, 'actions': actions},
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

Future<void> openAdministration(WidgetTester tester, MissionBoard board) async {
  tester.view.physicalSize = const Size(1400, 1000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(OuterOfficeApp(board: board, desktopWindows: false));
  await openPage(tester, 'Green Ink');
}

void main() {
  // The requests here expire at fixed times; the clock is held before them, so the tests do not
  // end when the real time passes them.
  final clock = ooClock;
  setUp(() => ooClock = () => DateTime.utc(2026, 12, 23, 12));
  tearDown(() => ooClock = clock);

  testWidgets('the board says a blocked Run waits for green ink', (
    tester,
  ) async {
    final gateway = FakeGreenInk();
    final board = await signedIn(gateway);
    addTearDown(board.dispose);
    expect(board.runs.single.reason, 'green-ink');
    await tester.pumpWidget(
      OuterOfficeApp(board: board, desktopWindows: false),
    );
    await openPage(tester, 'Missions');
    await tester.pumpAndSettle();
    expect(find.text('BLOCKED · GREEN INK'), findsOneWidget);
  });

  testWidgets('an operator signs a step for a chosen time with a note', (
    tester,
  ) async {
    final gateway = FakeGreenInk();
    final board = await signedIn(gateway);
    addTearDown(board.dispose);
    await openAdministration(tester, board);
    await tester.tap(tabOf('Inbox'));
    await tester.pumpAndSettle();

    expect(find.text('Let 007 push main'), findsOneWidget);
    expect(find.text('Agent 007'), findsOneWidget);
    expect(find.text('Mission mission-007'), findsOneWidget);
    expect(find.text('If nobody signs'), findsOneWidget);
    expect(
      find.text('The release branch passed review.', findRichText: true),
      findsOneWidget,
    );

    await tester.ensureVisible(find.text('Review and sign…'));
    await tester.tap(find.text('Review and sign…'));
    await tester.pumpAndSettle();
    expectNoBackdrop(find.byType(Dialog));
    expectNoBackdrop(find.byType(GreenInkPage));
    await tester.tap(find.text('1 hour'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('4 hours').last);
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'push only the tag');
    await tester.tap(find.text('Approve'));
    await tester.pumpAndSettle();

    final signed = gateway.requests.singleWhere(
      (request) => request.url.path.endsWith('/approve'),
    );
    expect(
      signed.url.path,
      '/v1/user/operations/G/green-ink/$requestId/approve',
    );
    expect(jsonDecode(signed.body), {
      'revision': 1,
      'expires_in_secs': 4 * 60 * 60,
      'note': 'push only the tag',
    });
    expect(find.text('Signed in green ink.'), findsOneWidget);
    expect(
      find.textContaining('No steps are waiting for green ink.'),
      findsOneWidget,
    );
  });

  // 400 characters of 3 bytes each: 1,200 bytes, over the default 1,024 though short in
  // characters, which is how a character count let it through.
  final wide = '€' * 400;

  test('a note is measured in bytes, trimmed, and 0 takes the bound away', () {
    expect(noteLimitReason(wide, 1024), contains('1200 bytes'));
    expect(noteLimitReason(wide, 1024), contains('at most 1024'));
    expect(noteLimitReason(wide, 1200), isNull);
    expect(noteLimitReason('  ${'x' * 1024}  ', 1024), isNull);
    expect(noteLimitReason(wide, 0), isNull);
  });

  testWidgets('a note over the byte limit is refused with the reason before '
      'anything is sent', (tester) async {
    final gateway = FakeGreenInk();
    final board = await signedIn(gateway);
    addTearDown(board.dispose);
    await openAdministration(tester, board);
    await tester.tap(find.text('Reject…'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), wide);
    await tester.tap(find.text('Reject'));
    await tester.pumpAndSettle();

    expect(find.textContaining('1200 bytes'), findsOneWidget);
    expect(
      find.text('Reject this step?'),
      findsOneWidget,
      reason: 'the dialog stays open',
    );
    expect(
      gateway.requests.where((request) => request.url.path.endsWith('/reject')),
      isEmpty,
    );
    await tester.enterText(find.byType(TextField), '€' * 300);
    await tester.tap(find.text('Reject'));
    await tester.pumpAndSettle();
    expect(
      gateway.requests.where((request) => request.url.path.endsWith('/reject')),
      hasLength(1),
    );
  });

  testWidgets('a rework note over the byte limit shows the reason', (
    tester,
  ) async {
    final gateway = FakeGreenInk();
    final board = await signedIn(
      gateway,
      actions: const ['mission.read', 'approval.decide'],
    );
    addTearDown(board.dispose);
    await openAdministration(tester, board);
    await tester.tap(find.text('Rework…'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), wide);
    await tester.tap(find.text('Send back'));
    await tester.pumpAndSettle();

    expect(find.textContaining('1200 bytes'), findsOneWidget);
    expect(
      gateway.requests.where((request) => request.url.path.endsWith('/rework')),
      isEmpty,
    );
  });

  testWidgets('a re-arm note over the byte limit shows the reason', (
    tester,
  ) async {
    final gateway = FakeGreenInk();
    final board = await signedIn(gateway);
    addTearDown(board.dispose);
    await openAdministration(tester, board);
    await tester.tap(tabOf('Expired'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Re-arm…'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), wide);
    await tester.tap(find.text('Re-arm'));
    await tester.pumpAndSettle();

    expect(find.textContaining('1200 bytes'), findsOneWidget);
    expect(
      gateway.requests.where((request) => request.url.path.endsWith('/rearm')),
      isEmpty,
    );
  });

  Future<void> expiredTab(WidgetTester tester, FakeGreenInk gateway) async {
    final board = await signedIn(gateway);
    addTearDown(board.dispose);
    await openAdministration(tester, board);
    await tester.tap(tabOf('Expired'));
    await tester.pumpAndSettle();
    expect(find.byType(ExpiredGreenInkPage), findsOneWidget);
  }

  const waits = ValueKey('expired-waits-for-mission');

  testWidgets('an expired request with a mode and not yet carried out says it '
      'waits for its Mission, and links to it', (tester) async {
    final gateway = FakeGreenInk()
      ..customRequest = {...pendingRequest(), 'on_expiry': 're_ask'};
    await expiredTab(tester, gateway);
    expect(find.byKey(waits), findsOneWidget);
    expect(
      find.descendant(
        of: find.byKey(waits),
        matching: find.textContaining('waits for its Mission'),
      ),
      findsOneWidget,
    );
    expect(
      find.descendant(
        of: find.byKey(waits),
        matching: find.textContaining('asked again'),
      ),
      findsOneWidget,
    );
    expect(
      find.descendant(of: find.byKey(waits), matching: find.byType(OoLink)),
      findsOneWidget,
      reason: 'a link to the Mission',
    );
  });

  testWidgets('a parked request, or one already carried out, does not say it '
      'waits', (tester) async {
    await expiredTab(tester, FakeGreenInk());
    expect(find.byKey(waits), findsNothing, reason: 'parked');
    await tester.pumpWidget(const SizedBox());
    await expiredTab(
      tester,
      FakeGreenInk()
        ..customRequest = {...pendingRequest(), 'on_expiry': 're_ask'}
        ..expiredRow = {'notified_at': 1_798_086_500.0},
    );
    expect(find.byKey(waits), findsNothing, reason: 'told');
  });

  testWidgets('the Expired tab lists what lapsed and re-arms it', (
    tester,
  ) async {
    final gateway = FakeGreenInk();
    final board = await signedIn(gateway);
    addTearDown(board.dispose);
    await openAdministration(tester, board);
    await tester.tap(tabOf('Expired'));
    await tester.pumpAndSettle();

    expect(find.byType(ExpiredGreenInkPage), findsOneWidget);
    expect(find.text('push · origin:refs/heads/main'), findsOneWidget);
    expect(
      find.text('The release branch passed review.', findRichText: true),
      findsOneWidget,
    );
    expect(find.textContaining('expired '), findsWidgets);

    await tester.tap(find.text('Re-arm…'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'back from leave');
    await tester.tap(find.text('Re-arm'));
    await tester.pumpAndSettle();

    final rearmed = gateway.requests.singleWhere(
      (request) => request.url.path.endsWith('/rearm'),
    );
    expect(
      rearmed.url.path,
      '/v1/user/operations/G/green-ink/$requestId/rearm',
    );
    expect(jsonDecode(rearmed.body), {'note': 'back from leave'});
    expect(find.text('It is waiting for a decision again.'), findsOneWidget);
    expect(
      find.text('No step has expired without a decision.'),
      findsOneWidget,
    );
  });

  testWidgets('the cards of the Expired tab do not touch', (tester) async {
    await expiredTab(tester, FakeGreenInk()..expiredRows = 2);
    final cards = find.descendant(
      of: find.byType(ExpiredGreenInkPage),
      matching: find.byType(Card),
    );
    expect(cards, findsNWidgets(2));
    final gap =
        tester.getTopLeft(cards.at(1)).dy -
        tester.getBottomLeft(cards.at(0)).dy;
    expect(gap, greaterThanOrEqualTo(8), reason: 'a gap between two cards');
  });

  testWidgets('a rejected request is listed and reopened', (tester) async {
    final gateway = FakeGreenInk()..rejection = true;
    final board = await signedIn(gateway);
    addTearDown(board.dispose);
    await openAdministration(tester, board);
    await tester.tap(tabOf('Expired'));
    await tester.pumpAndSettle();

    expect(find.textContaining('A rejection stands'), findsOneWidget);
    expect(find.text('push · origin:refs/heads/main'), findsOneWidget);
    expect(find.textContaining('rejected '), findsWidgets);

    await tester.tap(find.text('Reopen'));
    await tester.pumpAndSettle();

    final reopened = gateway.requests.singleWhere(
      (request) => request.url.path.endsWith('/rearm'),
    );
    expect(
      reopened.url.path,
      '/v1/user/operations/G/green-ink/$requestId/rearm',
    );
    expect(find.text('Reopen'), findsNothing);
    expect(find.textContaining('A rejection stands'), findsNothing);
  });

  testWidgets('the inbox says above the list what it left out', (tester) async {
    const notice = '2 records unreadable: green-ink-7, green-ink-9';
    final gateway = FakeGreenInk()..unreadable['/green-ink'] = notice;
    final board = await signedIn(gateway);
    addTearDown(board.dispose);
    await openAdministration(tester, board);
    await tester.tap(tabOf('Inbox'));
    await tester.pumpAndSettle();

    final said = find.text('Left out: $notice');
    expect(said, findsOneWidget);
    expect(
      tester.getBottomLeft(said).dy,
      lessThanOrEqualTo(tester.getTopLeft(find.text('Review and sign…')).dy),
    );

    // Nothing readable waits: the page does not say nothing waits.
    gateway.decided = true;
    await tester.tap(find.byTooltip('Refresh green ink'));
    await tester.pumpAndSettle();
    expect(said, findsOneWidget);
    expect(find.text('No steps are waiting for green ink.'), findsNothing);
    expect(
      find.text('No step that could be read is waiting for green ink.'),
      findsOneWidget,
    );

    gateway.unreadable.clear();
    await tester.tap(find.byTooltip('Refresh green ink'));
    await tester.pumpAndSettle();
    expect(said, findsNothing);
    expect(find.text('No steps are waiting for green ink.'), findsOneWidget);
  });

  testWidgets('the Expired tab says what each of its lists left out', (
    tester,
  ) async {
    final gateway = FakeGreenInk()
      ..unreadable['/green-ink/expired'] = '1 record unreadable: old-1'
      ..unreadable['/green-ink/rejected'] = '1 record unreadable: old-2';
    await expiredTab(tester, gateway);

    final expired = find.text('Left out: 1 record unreadable: old-1');
    final rejected = find.text('Left out: 1 record unreadable: old-2');
    expect(expired, findsOneWidget);
    expect(rejected, findsOneWidget);
    final card = find.text('push · origin:refs/heads/main');
    expect(
      tester.getBottomLeft(expired).dy,
      lessThanOrEqualTo(tester.getTopLeft(card).dy),
    );
    // The rejected list is empty and still says what it left out.
    expect(find.textContaining('A rejection stands'), findsOneWidget);

    // Neither list holds a readable record: the page does not say there is none.
    gateway.rearmed = true;
    await tester.tap(find.byTooltip('Refresh expired green ink'));
    await tester.pumpAndSettle();
    expect(card, findsNothing);
    expect(expired, findsOneWidget);
    expect(rejected, findsOneWidget);
    expect(find.text('No step has expired without a decision.'), findsNothing);
  });

  testWidgets('the Expired tab says that the rejected list was not read', (
    tester,
  ) async {
    final gateway = FakeGreenInk()..rejectedDown = true;
    await expiredTab(tester, gateway);

    const said = 'The gateway refused the rejected green ink.';
    expect(find.text(said, findRichText: true), findsOneWidget);
    expect(find.text('push · origin:refs/heads/main'), findsOneWidget);

    // With nothing expired, the page still does not say there is nothing.
    gateway.rearmed = true;
    await tester.tap(find.byTooltip('Refresh expired green ink'));
    await tester.pumpAndSettle();
    expect(find.text(said, findRichText: true), findsOneWidget);
    expect(find.text('No step has expired without a decision.'), findsNothing);

    gateway.rejectedDown = false;
    await tester.tap(find.byTooltip('Refresh expired green ink'));
    await tester.pumpAndSettle();
    expect(find.text(said, findRichText: true), findsNothing);
    expect(
      find.text('No step has expired without a decision.'),
      findsOneWidget,
    );
  });

  testWidgets('a note of what was left out names its Operation when several '
      'are shown', (tester) async {
    final gateway = FakeGreenInk()
      ..unreadable['/G/green-ink'] = '1 record unreadable: old-1';
    final board = await signedIn(gateway, operations: const ['G', 'L']);
    addTearDown(board.dispose);
    await openAdministration(tester, board);
    await tester.tap(tabOf('Inbox'));
    await tester.pumpAndSettle();
    expect(
      find.text('Operation G: Left out: 1 record unreadable: old-1'),
      findsOneWidget,
    );
    expect(find.textContaining('Left out'), findsOneWidget);
  });

  testWidgets('All Operations is the inbox, each request signed in its own', (
    tester,
  ) async {
    final gateway = FakeGreenInk()..failing.add('L');
    final board = await signedIn(gateway, operations: const ['G', 'L']);
    addTearDown(board.dispose);
    await openAdministration(tester, board);
    await tester.tap(tabOf('Inbox'));
    await tester.pumpAndSettle();

    expect(find.text('All Operations'), findsOneWidget);
    expect(find.text('Operation G'), findsOneWidget);
    expect(find.textContaining('Operation L: '), findsOneWidget);
    await tester.ensureVisible(find.text('Review and sign…'));
    await tester.tap(find.text('Review and sign…'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Approve'));
    await tester.pumpAndSettle();
    expect(
      gateway.requests
          .singleWhere((request) => request.url.path.endsWith('/approve'))
          .url
          .path,
      '/v1/user/operations/G/green-ink/$requestId/approve',
    );
  });

  testWidgets('the inbox narrows by Mission from its menu, and widens again', (
    tester,
  ) async {
    final gateway = FakeGreenInk();
    final board = await signedIn(gateway);
    addTearDown(board.dispose);
    await openAdministration(tester, board);
    await tester.tap(tabOf('Inbox'));
    await tester.pumpAndSettle();

    await tester.tap(find.text('Add filter'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Mission'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('mission-007'));
    await tester.pumpAndSettle();
    expect(
      find.text('Mission: mission-007', findRichText: true),
      findsOneWidget,
    );
    expect(find.text('Let 007 push main'), findsOneWidget);

    await tester.tap(find.byTooltip('Remove this filter'));
    await tester.pumpAndSettle();
    expect(find.text('Mission: mission-007', findRichText: true), findsNothing);
    expect(find.text('Let 007 push main'), findsOneWidget);
  });

  testWidgets('an operator rejects a step with a reason', (tester) async {
    final gateway = FakeGreenInk();
    final board = await signedIn(
      gateway,
      actions: const ['mission.read', 'approval.decide'],
    );
    addTearDown(board.dispose);
    await openAdministration(tester, board);
    expect(find.text('Class authorisations'), findsNothing);

    await tester.tap(find.text('Reject…'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'not before the audit');
    await tester.tap(find.text('Reject'));
    await tester.pumpAndSettle();
    final refused = gateway.requests.singleWhere(
      (request) => request.url.path.endsWith('/reject'),
    );
    expect(jsonDecode(refused.body), {
      'revision': 1,
      'reason': 'not before the audit',
    });
  });

  testWidgets('class authorisations are listed and a live one is revoked', (
    tester,
  ) async {
    final gateway = FakeGreenInk();
    final board = await signedIn(
      gateway,
      actions: const ['mission.read', 'approval.class'],
    );
    addTearDown(board.dispose);
    await openAdministration(tester, board);
    expect(find.text('Green ink'), findsNothing);

    expect(find.text('push · origin:refs/heads/ai6/*'), findsOneWidget);
    expect(find.textContaining('1/3 uses'), findsOneWidget);
    expect(find.textContaining('signed by operator-m'), findsOneWidget);
    await tester.tap(find.text('Revoke'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Keep it'));
    await tester.pumpAndSettle();
    expect(
      gateway.requests.where((request) => request.method == 'DELETE'),
      isEmpty,
    );

    await tester.tap(find.text('Revoke'));
    await tester.pumpAndSettle();
    await tester.pump(const Duration(milliseconds: 600));
    await tester.tap(find.text('Revoke').last);
    await tester.pumpAndSettle();

    final revoke = gateway.requests.singleWhere(
      (request) => request.method == 'DELETE',
    );
    expect(
      revoke.url.path,
      '/v1/user/operations/G/class-authorizations/$classId',
    );
    expect(find.text('REVOKED'), findsOneWidget);
  });

  testWidgets('without approval permissions there is nothing to sign', (
    tester,
  ) async {
    final gateway = FakeGreenInk();
    final board = await signedIn(gateway, actions: const ['mission.read']);
    addTearDown(board.dispose);
    expect(board.greenInkOperations, isEmpty);
    expect(board.classAuthorizationOperations, isEmpty);
    await tester.pumpWidget(
      OuterOfficeApp(board: board, desktopWindows: false),
    );
    await tester.pumpAndSettle();
    expect(await offersPage(tester, 'Green Ink'), isFalse);
    expect(
      gateway.requests.where(
        (request) => request.url.path.startsWith('/v1/user/operations/'),
      ),
      isEmpty,
    );
  });

  testWidgets('revisions show diff, rework and talk it over post to gateway', (
    tester,
  ) async {
    final gateway = FakeGreenInk()
      ..customRequest = {
        ...pendingRequest(),
        'scope': {'kind': 'push', 'target': 'origin:refs/heads/staging'},
        'reason': 'Push staging only after review.',
        'revision': 2,
        'earlier': [
          {
            'revision': 1,
            'target': 'origin:refs/heads/main',
            'reason': 'The release branch passed review.',
            'at': 1_798_000_000.0,
          },
        ],
        'thread': [
          {
            'at': 1_798_000_040.0,
            'by': 'operator-007',
            'kind': 'say',
            'text': 'Why main instead of staging?',
            'revision': 1,
          },
          {
            'at': 1_798_000_050.0,
            'by': '007',
            'kind': 'reply',
            'text': 'Staging is safer tonight.',
            'revision': 1,
          },
        ],
      };
    final board = await signedIn(
      gateway,
      actions: const ['mission.read', 'approval.decide'],
    );
    addTearDown(board.dispose);
    await openAdministration(tester, board);

    expect(find.text('Revision 2'), findsOneWidget);
    expect(find.text('Thread'), findsOneWidget);
    expect(
      find.text('Staging is safer tonight.', findRichText: true),
      findsOneWidget,
    );

    await tester.tap(find.text('What changed'));
    await tester.pumpAndSettle();
    expect(find.textContaining('Changes from revision 1 to 2'), findsOneWidget);
    expect(find.text('- origin:refs/heads/main'), findsOneWidget);
    expect(find.text('+ origin:refs/heads/staging'), findsOneWidget);

    await tester.ensureVisible(find.text('Talk it over…'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Talk it over…'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'Check CI first.');
    await tester.tap(find.text('Send'));
    await tester.pumpAndSettle();

    final say = gateway.requests.singleWhere(
      (request) => request.url.path.endsWith('/say'),
    );
    expect(jsonDecode(say.body), {'revision': 2, 'text': 'Check CI first.'});
    expect(find.text('Waiting for Agent'), findsOneWidget);
  });

  testWidgets('rework sends note back to the Agent', (tester) async {
    final gateway = FakeGreenInk();
    final board = await signedIn(
      gateway,
      actions: const ['mission.read', 'approval.decide'],
    );
    addTearDown(board.dispose);
    await openAdministration(tester, board);

    await tester.tap(find.text('Rework…'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'Narrow to staging branch');
    await tester.tap(find.text('Send back'));
    await tester.pumpAndSettle();

    final rework = gateway.requests.singleWhere(
      (request) => request.url.path.endsWith('/rework'),
    );
    expect(jsonDecode(rework.body), {
      'revision': 1,
      'note': 'Narrow to staging branch',
    });
    expect(find.text('Waiting for Agent'), findsOneWidget);
  });

  testWidgets(
    'the deadline shows what the expiry does and what is recommended',
    (tester) async {
      final gateway = FakeGreenInk()
        ..customRequest = {
          ...pendingRequest(),
          'options': [
            {
              'id': 'staging',
              'title': 'Push staging',
              'target': 'origin:refs/heads/staging',
            },
            {
              'id': 'main',
              'title': 'Push main',
              'target': 'origin:refs/heads/main',
            },
          ],
          'recommended': 'staging',
          'on_expiry': 'enact_recommendation',
        };
      final board = await signedIn(
        gateway,
        actions: const ['mission.read', 'approval.decide'],
      );
      addTearDown(board.dispose);
      await openAdministration(tester, board);

      expect(
        find.textContaining('Option staging is enacted, '),
        findsOneWidget,
      );
      expect(find.text('Recommended'), findsOneWidget);
      // A request that names no mode is parked, and says so.
      expect(
        GreenInkRequestSummary.fromJson(pendingRequest()).onExpiryText,
        'parked, not refused',
      );
    },
  );

  const referred = {
    'request': 'gi-1',
    'operation': 'G',
    'report': 'r-1',
    'by': 'charge:operation:G',
    'recommended': 'approve',
    'reason': 'nobody calls\u200B it',
    'on_expiry': 'park',
    'parks_because': 'the switch is re_ask',
  };

  testWidgets('a referred question shows who recommends what, and what its '
      'expiry does', (tester) async {
    final gateway = FakeGreenInk()
      ..customRequest = {
        ...pendingRequest(),
        'recommended': 'approve',
        'referred': referred,
      };
    final board = await signedIn(
      gateway,
      actions: const ['mission.read', 'approval.decide'],
    );
    addTearDown(board.dispose);
    await openAdministration(tester, board);

    expect(find.text('Approve'), findsWidgets);
    expect(find.textContaining('charge:operation:G'), findsOneWidget);
    expect(find.textContaining('nobody calls'), findsOneWidget);
    expect(find.textContaining('\u200B', findRichText: true), findsNothing);
    expect(find.textContaining('Parked, not refused, '), findsOneWidget);
    expect(find.text('the switch is re_ask'), findsOneWidget);
  });

  testWidgets('a question asked again says who rejected it before, and why', (
    tester,
  ) async {
    final gateway = FakeGreenInk()
      ..customRequest = {
        ...pendingRequest(),
        'referred': {
          ...referred,
          'rejected': {
            'request': 'gi-0',
            'by': 'ana',
            'at': 1_798_000_000.0,
            'note': 'keep\u200B it',
          },
        },
      };
    final board = await signedIn(
      gateway,
      actions: const ['mission.read', 'approval.decide'],
    );
    addTearDown(board.dispose);
    await openAdministration(tester, board);

    expect(find.text('Rejected before by'), findsOneWidget);
    expect(find.textContaining('ana'), findsWidgets);
    expect(find.text('Their note'), findsOneWidget);
    expect(find.textContaining('keep'), findsOneWidget);
    expect(find.textContaining('\u200B', findRichText: true), findsNothing);
    expect(find.text('Rework…'), findsOneWidget);
  });

  testWidgets('a question nobody answers is only signed or rejected', (
    tester,
  ) async {
    final gateway = FakeGreenInk()
      ..customRequest = {
        ...pendingRequest(),
        'words_refused': 'nobody answers it',
      };
    final board = await signedIn(
      gateway,
      actions: const ['mission.read', 'approval.decide'],
    );
    addTearDown(board.dispose);
    await openAdministration(tester, board);

    expect(find.text('Review and sign…'), findsOneWidget);
    expect(find.text('Reject…'), findsOneWidget);
    expect(find.text('Rework…'), findsNothing);
    expect(find.text('Talk it over…'), findsNothing);
    expect(find.byTooltip('More actions'), findsNothing);
  });

  testWidgets('a parked question says why it is parked', (tester) async {
    final gateway = FakeGreenInk()
      ..expiredRow = {
        'referred': {
          ...referred,
          'reason': 'nobody calls it',
          'on_expiry': 'enact_recommendation',
          'parked_at': 1_798_086_500.0,
          'parked_because': 'the switch is off now',
        },
      };
    await expiredTab(tester, gateway);
    expect(find.text('Parked because'), findsOneWidget);
    expect(find.text('the switch is off now'), findsOneWidget);
    expect(find.text('Parked then because', findRichText: true), findsNothing);
    expect(find.byKey(waits), findsNothing);
  });

  testWidgets('picking an offered option approves only that option', (
    tester,
  ) async {
    final gateway = FakeGreenInk()
      ..customRequest = {
        ...pendingRequest(),
        'options': [
          {
            'id': 'staging',
            'title': 'Push staging',
            'target': 'origin:refs/heads/staging',
            'detail': 'Safest choice',
          },
          {
            'id': 'main',
            'title': 'Push main',
            'target': 'origin:refs/heads/main',
          },
        ],
      };
    final board = await signedIn(
      gateway,
      actions: const ['mission.read', 'approval.decide'],
    );
    addTearDown(board.dispose);
    await openAdministration(tester, board);

    // Approve button stays disabled until an option is selected.
    await tester.ensureVisible(find.text('Review and sign…'));
    await tester.tap(find.text('Review and sign…'));
    await tester.pumpAndSettle();
    expect(find.byType(Dialog), findsNothing);

    await tester.tap(find.textContaining('Push staging'));
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.text('Review and sign…'));
    await tester.tap(find.text('Review and sign…'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Approve'));
    await tester.pumpAndSettle();

    final signed = gateway.requests.singleWhere(
      (request) => request.url.path.endsWith('/approve'),
    );
    expect(jsonDecode(signed.body), {
      'revision': 1,
      'expires_in_secs': 3600,
      'option': 'staging',
    });
  });

  testWidgets(
    'ask_person form answers submit under mission.read without decide actions',
    (tester) async {
      final gateway = FakeGreenInk()
        ..customRequest = {
          ...pendingRequest(),
          'scope': {'kind': 'question', 'target': 'Deploy target'},
          'reason': 'Pick an environment before deploying.',
          'question': true,
          'title': 'Deploy target',
          'form': {
            'type': 'object',
            'required': ['env'],
            'properties': {
              'env': {
                'type': 'string',
                'title': 'Environment',
                'default': 'staging',
              },
            },
          },
        };
      final board = await signedIn(gateway, actions: const ['mission.read']);
      addTearDown(board.dispose);

      tester.view.physicalSize = const Size(1400, 1000);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: GreenInkPage(
              board: board,
              route: const OoRoute(OoPage.greenInk),
              onRoute: (_) {},
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text('Question · Deploy target'), findsOneWidget);
      expect(find.text('Submit answers'), findsOneWidget);
      expect(find.text('Review and sign…'), findsNothing);
      expect(find.text('Reject…'), findsNothing);
      expect(find.text('Rework…'), findsNothing);
      expect(find.text('Talk it over…'), findsNothing);

      await tester.enterText(
        find.byKey(const Key('form-field-env')),
        'production',
      );
      await tester.ensureVisible(find.text('Submit answers'));
      await tester.tap(find.text('Submit answers'));
      await tester.pumpAndSettle();

      final answered = gateway.requests.singleWhere(
        (request) => request.url.path.endsWith('/answer'),
      );
      expect(jsonDecode(answered.body), {
        'revision': 1,
        'answers': {'env': 'production'},
      });
    },
  );

  testWidgets('the dialog shows the reason and the answers that are sent', (
    tester,
  ) async {
    final reason = 'Push after\u200B review. ${'a-very-long-word-' * 40}';
    final gateway = FakeGreenInk()
      ..customRequest = {
        ...pendingRequest(),
        'reason': reason,
        'form': {
          'type': 'object',
          'properties': {
            'branch': {'type': 'string', 'title': 'Branch', 'default': 'main'},
            'token': {
              'type': 'string',
              'title': 'Deploy token',
              'x-sensitive': true,
            },
          },
        },
      };
    final board = await signedIn(
      gateway,
      actions: const ['mission.read', 'approval.decide'],
    );
    addTearDown(board.dispose);
    final semantics = tester.ensureSemantics();
    for (final size in const [Size(1400, 1000), Size(360, 640)]) {
      tester.view.physicalSize = size;
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      await tester.pumpWidget(
        MaterialApp(
          key: ValueKey(size),
          home: Scaffold(
            body: GreenInkPage(
              board: board,
              route: const OoRoute(OoPage.greenInk),
              onRoute: (_) {},
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byKey(const Key('form-field-token')),
        'sk-never-shown',
      );
      await tester.ensureVisible(find.text('Review and sign…'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Review and sign…'));
      await tester.pumpAndSettle();

      final dialog = find.byType(AlertDialog);
      Finder within(String text) =>
          find.descendant(of: dialog, matching: find.textContaining(text));
      expect(within('Push after<U+200B> review.'), findsOneWidget);
      expect(within('Your answers, as sent'), findsOneWidget);
      expect(within('Branch'), findsOneWidget);
      expect(within('main'), findsWidgets);
      expect(within('Deploy token'), findsOneWidget);
      expect(within('given'), findsOneWidget);
      expect(within('sk-never-shown'), findsNothing);
      expect(
        find.bySemanticsLabel(RegExp('Deploy token\ngiven')),
        findsOneWidget,
      );
      expect(tester.takeException(), isNull, reason: '$size');

      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
    }
    semantics.dispose();
  });

  testWidgets('the comparison names the options and form fields that changed', (
    tester,
  ) async {
    Map<String, Object?> option(String id, String title, String detail) => {
      'id': id,
      'title': title,
      'target': 'origin:refs/heads/$id',
      'detail': detail,
    };
    Map<String, Object?> form(Map<String, Object?> properties) => {
      'type': 'object',
      'properties': properties,
    };
    final gateway = FakeGreenInk()
      ..customRequest = {
        ...pendingRequest(),
        'revision': 2,
        'options': [
          option('main', 'Release', 'Tag and publish.'),
          option('next', 'Preview', 'Publish a preview.'),
        ],
        'form': form({
          'env': {'type': 'string', 'title': 'Environment', 'default': 'prod'},
          'note': {'type': 'string', 'title': 'Release note'},
        }),
        'earlier': [
          {
            'revision': 1,
            'target': 'origin:refs/heads/main',
            'reason': 'The release branch passed review.',
            'options': [
              option('main', 'Release', 'Tag only.'),
              option('hold', 'Wait', 'Do nothing.'),
            ],
            'form': form({
              'env': {
                'type': 'string',
                'title': 'Environment',
                'default': 'staging',
              },
              'window': {'type': 'string', 'title': 'Window'},
            }),
            'at': 1_798_000_000.0,
          },
        ],
      };
    final board = await signedIn(
      gateway,
      actions: const ['mission.read', 'approval.decide'],
    );
    addTearDown(board.dispose);
    await openAdministration(tester, board);
    await tester.tap(find.text('What changed'));
    await tester.pumpAndSettle();

    for (final heading in const [
      'Changed option: Release',
      'New option: Preview',
      'Removed option: Wait',
      'Changed form field: Environment',
      'New form field: Release note',
      'Removed form field: Window',
    ]) {
      expect(find.text(heading), findsOneWidget, reason: heading);
    }
    expect(find.text('- Tag only.'), findsOneWidget);
    expect(find.text('+ Tag and publish.'), findsOneWidget);
    expect(find.textContaining('"default": "prod"'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('approving a step with a form includes validated form answers', (
    tester,
  ) async {
    final gateway = FakeGreenInk()
      ..customRequest = {
        ...pendingRequest(),
        'form': {
          'type': 'object',
          'required': ['branch'],
          'properties': {
            'branch': {'type': 'string', 'title': 'Branch', 'default': 'main'},
          },
        },
      };
    final board = await signedIn(
      gateway,
      actions: const ['mission.read', 'approval.decide'],
    );
    addTearDown(board.dispose);
    await openAdministration(tester, board);

    await tester.ensureVisible(find.text('Review and sign…'));
    await tester.tap(find.text('Review and sign…'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Approve'));
    await tester.pumpAndSettle();

    final approved = gateway.requests.singleWhere(
      (request) => request.url.path.endsWith('/approve'),
    );
    expect(jsonDecode(approved.body), {
      'revision': 1,
      'expires_in_secs': 3600,
      'answers': {'branch': 'main'},
    });
  });

  testWidgets(
    'a signature names the revision the dialog opened with, though the page moved on',
    (tester) async {
      final gateway = FakeGreenInk();
      final board = await signedIn(
        gateway,
        actions: const ['mission.read', 'approval.decide'],
      );
      addTearDown(board.dispose);
      await openAdministration(tester, board);

      await tester.ensureVisible(find.text('Review and sign…'));
      await tester.tap(find.text('Review and sign…'));
      await tester.pumpAndSettle();
      expect(
        find.descendant(
          of: find.byType(Dialog),
          matching: find.text('Revision 1'),
        ),
        findsOneWidget,
      );
      // The Agent asks again while the dialog is open, and the page behind it reads revision 2.
      gateway.customRequest = {
        ...pendingRequest(),
        'revision': 2,
        'scope': {'kind': 'push', 'target': 'origin:refs/heads/staging'},
      };
      await board.refresh();
      await tester.pump();
      await tester.tap(find.text('Approve'));
      await tester.pumpAndSettle();
      final signed = gateway.requests.singleWhere(
        (request) => request.url.path.endsWith('/approve'),
      );
      expect((jsonDecode(signed.body) as Map)['revision'], 1);
    },
  );

  testWidgets(
    'a decision on a changed request says nothing was signed, keeps the note and signs nothing from there',
    (tester) async {
      final gateway = FakeGreenInk()
        ..refuseDecision = () => http.Response(
          jsonEncode({
            'error': 'you read revision 1; revision 2 waits now',
            'signed': 1,
            'waiting': 2,
            'awaiting': 'person',
            'revised_by': 'quill',
            'revised_at': 1_798_000_300.0,
          }),
          409,
        );
      final board = await signedIn(
        gateway,
        actions: const ['mission.read', 'approval.decide'],
      );
      addTearDown(board.dispose);
      await openAdministration(tester, board);

      await tester.ensureVisible(find.text('Review and sign…'));
      await tester.tap(find.text('Review and sign…'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), 'push only the tag');
      await tester.tap(find.text('Approve'));
      await tester.pumpAndSettle();

      expect(
        find.text(
          'Nothing was signed. quill changed the request while you were '
          'reading. You read revision 1; revision 2 is waiting now.',
        ),
        findsOneWidget,
      );
      expect(find.textContaining('push only the tag'), findsOneWidget);
      expect(
        find.text('Approve'),
        findsNothing,
        reason: 'no way to sign from here',
      );
      expect(find.text('Read revision 2'), findsOneWidget);
      expect(
        gateway.requests.where(
          (request) => request.url.path.endsWith('/approve'),
        ),
        hasLength(1),
      );

      // The new revision is read, and the note comes with the person to the next dialog.
      gateway
        ..refuseDecision = null
        ..customRequest = {...pendingRequest(), 'revision': 2};
      await tester.tap(find.text('Read revision 2'));
      await tester.pumpAndSettle();
      await tester.ensureVisible(find.text('Review and sign…'));
      await tester.tap(find.text('Review and sign…'));
      await tester.pumpAndSettle();
      expect(
        find.descendant(
          of: find.byType(Dialog),
          matching: find.text('Revision 2'),
        ),
        findsOneWidget,
      );
      expect(find.text('push only the tag'), findsOneWidget);
    },
  );

  testWidgets(
    'a request someone else decided says who, and a post with no answer is not repeated',
    (tester) async {
      final gateway = FakeGreenInk()
        ..refuseDecision = () => http.Response(
          jsonEncode({
            'error': 'the request was already approved by marta',
            'signed': 1,
            'waiting': 1,
            'awaiting': 'person',
            'revised_by': '007',
            'revised_at': 1_798_000_000.0,
            'decided': {
              'by': 'Marta',
              'decision': 'rejected',
              'at': 1_798_000_300.0,
            },
          }),
          409,
        );
      final board = await signedIn(
        gateway,
        actions: const ['mission.read', 'approval.decide'],
      );
      addTearDown(board.dispose);
      await openAdministration(tester, board);
      await tester.ensureVisible(find.text('Review and sign…'));
      await tester.tap(find.text('Review and sign…'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Approve'));
      await tester.pumpAndSettle();
      expect(
        find.textContaining('Nothing was signed by you. Marta refused it at '),
        findsOneWidget,
      );
      expect(find.textContaining('Read revision'), findsNothing);
      await tester.tap(find.text('Close'));
      await tester.pumpAndSettle();

      // A refusal the gateway writes as plain text is shown as it is.
      gateway.refuseDecision = () =>
          http.Response('the note is longer than 2000 bytes', 400);
      await tester.ensureVisible(find.text('Review and sign…'));
      await tester.tap(find.text('Review and sign…'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Approve'));
      await tester.pumpAndSettle();
      expect(
        find.textContaining('the note is longer than 2000 bytes'),
        findsOneWidget,
      );
      expect(find.textContaining('FormatException'), findsNothing);
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();

      // A post that got no answer: it is not known, the person looks again, and nothing posts.
      gateway
        ..refuseDecision = null
        ..silent = true;
      await tester.ensureVisible(find.text('Review and sign…'));
      await tester.tap(find.text('Review and sign…'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Approve'));
      await tester.pumpAndSettle();
      expect(find.text('It is not known if this was signed.'), findsOneWidget);
      final posts = gateway.requests
          .where((request) => request.url.path.endsWith('/approve'))
          .length;
      await tester.tap(find.text('Check'));
      await tester.pumpAndSettle();
      expect(find.text('It is still waiting at revision 1.'), findsOneWidget);
      expect(
        gateway.requests.where(
          (request) => request.url.path.endsWith('/approve'),
        ),
        hasLength(posts),
        reason: 'looking again never posts',
      );
    },
  );
}
