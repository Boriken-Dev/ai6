import 'dart:convert';

import 'package:flutter/services.dart';

import 'tab_finders.dart';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/access/person_hub.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/top_bar.dart' show UserChip;
import 'package:outer_office/widgets/oo_entity_hub.dart';
import 'package:outer_office/widgets/oo_fact.dart';

import 'routes_test.dart' show browserBackTo, locations;

/// [board] opened at the web location [location], in a window [width] wide.
Future<List<MethodCall>> _open(
  WidgetTester tester,
  MissionBoard board,
  String location, {
  double width = 1400,
}) async {
  tester.view
    ..physicalSize = Size(width, 900)
    ..devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  tester.binding.platformDispatcher.defaultRouteNameTestValue = location;
  addTearDown(tester.binding.platformDispatcher.clearDefaultRouteNameTestValue);
  final reported = <MethodCall>[];
  tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
    SystemChannels.navigation,
    (call) async {
      reported.add(call);
      return null;
    },
  );
  addTearDown(
    () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.navigation,
      null,
    ),
  );
  addTearDown(board.dispose);
  await tester.pumpWidget(OuterOfficeApp(board: board, desktopWindows: false));
  await tester.pumpAndSettle();
  return reported;
}

MissionBoard _demo() => MissionBoard(
  apiOrigin: Uri.parse('https://oo.example'),
  demo: true,
  pollInterval: null,
);

/// The page's row [name], saying [value] when it is given.
Finder _fact(String name, [String? value]) => find.byWidgetPredicate(
  (widget) =>
      widget is OoFact &&
      widget.name == name &&
      (value == null || widget.value == value),
);

/// What the page is titled.
String _title(WidgetTester tester) =>
    tester.widget<OoEntityHeader>(find.byType(OoEntityHeader)).title;

/// The label of the tab the hub shows.
String _shown(WidgetTester tester) => shownTab(tester);

http.Response _json(Object body) => http.Response(
  jsonEncode(body),
  200,
  headers: {'content-type': 'application/json'},
);

/// A signed-in board of person `op-1` (account `operator`) with [global] actions, answering
/// the accounts, the keys of two people, the access check and who each subject of [people] is.
MissionBoard _signedIn(
  List<String> global, {
  List<http.Request>? requests,
  List<String> audit = const [],
  Map<String, Object> people = const {},
}) {
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    pollInterval: null,
    client: MockClient((request) async {
      requests?.add(request);
      const one = '/v1/user/principals/';
      if (request.url.path.startsWith(one)) {
        final subject = Uri.decodeComponent(
          request.url.path.substring(one.length),
        );
        final person = people[subject];
        return person == null ? http.Response('', 404) : _json(person);
      }
      return switch (request.url.path) {
        '/v1/user/accounts' => _json([
          {
            'name': 'operator',
            'groups': ['field'],
            'disabled': false,
          },
          {
            'name': 'ana',
            'groups': ['analysts'],
            'disabled': true,
          },
        ]),
        '/v1/user/keys' => _json([
          {
            'id': 'k-op',
            'name': 'ci-key',
            'scopes': ['mission.read@operation:G'],
            'created_at': 1.0,
            'expires_at': null,
            'last_used_at': null,
            'owner_id': 'op-1',
            'owner_name': 'operator',
          },
          {
            'id': 'k-ana',
            'name': 'ana-laptop',
            'scopes': ['mission.read@operation:G'],
            'created_at': 1.0,
            'expires_at': null,
            'last_used_at': null,
            'owner_id': 'ana',
            'owner_name': 'ana',
          },
        ]),
        '/v1/user/access' => _json({
          'revision': '1',
          'writable': false,
          'roles': <Object>[],
          'rules': <Object>[],
          'delegable': <String>[],
        }),
        '/v1/user/access/check' => _json({
          'allowed': true,
          'tier': 'global',
          'rule_index': 2,
          'role': 'reader',
        }),
        _ => http.Response('[]', 200),
      };
    }),
  );
  board.accessToken = 'user-token';
  board.loading = false;
  board.userSession = UserSessionSummary(
    personId: 'op-1',
    name: 'operator',
    displayName: 'Operator One',
    groups: const ['field'],
    expiresAt: 1e12,
    operations: [
      UserOperationAccess(
        operationId: 'G',
        actions: ['mission.read', ...audit],
      ),
    ],
    globalActions: global,
  );
  return board;
}

void main() {
  const demoTabs = {
    'overview': ('Overview', 'Person ID'),
    'permissions': ('Permissions', 'Your access by Operation'),
    'memory': ('Moneypenny memory and pages', null),
    'preferences': ('Preferences', 'Wallpaper'),
    'audit': ('Audit trail', null),
  };

  for (final MapEntry(:key, :value) in demoTabs.entries) {
    testWidgets('the $key tab of a person deep-links', (tester) async {
      await _open(tester, _demo(), '/profile?tab=$key');
      expect(_shown(tester), value.$1);
      if (value.$2 case final marker?) {
        expect(find.text(marker), findsWidgets);
      }
    });
  }

  testWidgets('a tab change writes tab= and Back returns to the tab before', (
    tester,
  ) async {
    final reported = await _open(tester, _demo(), '/profile');
    expect(_shown(tester), 'Overview');
    await tester.tap(find.text('Preferences'));
    await tester.pumpAndSettle();
    expect(locations(reported).last, ('/profile?tab=preferences', false));
    await browserBackTo(tester, '/profile');
    expect(_shown(tester), 'Overview');
  });

  test('another person\'s page shows only what the viewer may read', () {
    final plain = _signedIn(const []);
    expect(personHubTabs(plain, own: false), ['overview']);
    expect(personHubTabs(plain, own: true), [
      'overview',
      'permissions',
      'keys',
      'preferences',
    ]);
    final reader = _signedIn(const ['access.read']);
    expect(personHubTabs(reader, own: false), ['overview', 'permissions']);
    final admin = _signedIn(
      const ['access.read', 'account.manage'],
      audit: const ['audit.read'],
    );
    expect(personHubTabs(admin, own: false), [
      'overview',
      'permissions',
      'keys',
      'audit',
    ]);
    plain.dispose();
    reader.dispose();
    admin.dispose();
  });

  testWidgets('a viewer without access.read sees no other person\'s '
      'permissions tab', (tester) async {
    await _open(
      tester,
      _signedIn(const []),
      '/profile?person_id=person%3Aana&tab=permissions',
    );
    expect(find.text('Permissions'), findsNothing);
    expect(_fact('Person ID', 'ana'), findsOneWidget);
  });

  testWidgets('the account chip opens a popover that opens the account page '
      'and signs out', (tester) async {
    final reported = await _open(tester, _signedIn(const []), '/overview');
    await tester.tap(find.byType(UserChip));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('operator-popover')), findsOneWidget);
    final popover = find.byKey(const ValueKey('operator-popover'));
    expect(
      find.descendant(of: popover, matching: find.text('Operator One')),
      findsOneWidget,
    );
    expect(
      find.descendant(of: popover, matching: find.text('field')),
      findsOneWidget,
    );
    expect(find.text('Open my account'), findsOneWidget);
    expect(find.text('Sign out'), findsOneWidget);
    await tester.tap(find.text('Open my account'));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('operator-popover')), findsNothing);
    expect(locations(reported).last.$1, '/profile');
    expect(find.byType(PersonHub), findsOneWidget);
    expect(_fact('Person ID', 'op-1'), findsOneWidget);
  });

  testWidgets("#/profile is the signed-in person's own hub", (tester) async {
    await _open(tester, _signedIn(const ['access.read']), '/profile');
    final own = tester.widget<PersonHub>(find.byType(PersonHub));
    expect(own.route['person_id'], isNull);
    expect(_fact('Person ID', 'op-1'), findsOneWidget);
  });

  testWidgets('the Accounts row of the person lands on the same hub', (
    tester,
  ) async {
    await _open(
      tester,
      _signedIn(const ['access.read', 'account.manage']),
      '/access?tab=accounts',
    );
    await tester.tap(find.text('operator'));
    await tester.pumpAndSettle();
    final row = tester.widget<PersonHub>(find.byType(PersonHub));
    expect(row.route['person_id'], 'account:operator');
    expect(isOwnPerson(row.board, 'account:operator'), isTrue);
    expect(_fact('Person ID', 'op-1'), findsOneWidget, reason: 'the same hub');
  });

  testWidgets('another person\'s page reads their groups and, with '
      'account.manage, their keys alone', (tester) async {
    await _open(
      tester,
      _signedIn(const ['access.read', 'account.manage']),
      '/profile?person_id=account%3Aana',
    );
    expect(find.text('analysts'), findsOneWidget);
    expect(_fact('Account', 'disabled'), findsOneWidget);
    await tester.tap(find.text('API keys'));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('person-key-k-ana')), findsOneWidget);
    expect(find.byKey(const ValueKey('person-key-k-op')), findsNothing);
  });

  const ana = {
    'id': 'S-1-5-21-7',
    'name': 'aortiz',
    'display_name': 'Ana Ortiz',
    'first_name': 'Ana',
    'last_name': 'Ortiz',
    'email': 'ana@example.org',
    'label': 'Ana Ortiz',
    'groups': ['analysts'],
    'last_seen': 5.0,
  };

  testWidgets('a directory person is titled by name, and the ID and the groups '
      'are rows below it', (tester) async {
    await _open(
      tester,
      _signedIn(
        const ['access.read'],
        people: const {'person:S-1-5-21-7': ana},
      ),
      '/profile?person_id=person%3AS-1-5-21-7',
    );
    expect(_title(tester), 'Ana Ortiz');
    expect(_fact('Username', 'aortiz'), findsOneWidget);
    expect(_fact('First name', 'Ana'), findsOneWidget);
    expect(_fact('Last name', 'Ortiz'), findsOneWidget);
    expect(_fact('Email', 'ana@example.org'), findsOneWidget);
    expect(_fact('Person ID', 'S-1-5-21-7'), findsOneWidget);
    expect(
      find.text('S-1-5-21-7'),
      findsOneWidget,
      reason: 'the ID is in its row alone',
    );
    expect(
      find.descendant(of: _fact('Groups'), matching: find.text('analysts')),
      findsOneWidget,
    );
  });

  testWidgets('a field the gateway left out has no row', (tester) async {
    await _open(
      tester,
      _signedIn(
        const [],
        audit: const ['audit.read'],
        people: {
          'person:S-1-5-21-7': {...ana}..remove('email'),
        },
      ),
      '/profile?person_id=person%3AS-1-5-21-7',
    );
    expect(_title(tester), 'Ana Ortiz');
    expect(find.text('Email'), findsNothing);
  });

  testWidgets('a local account with no names is titled by its own', (
    tester,
  ) async {
    await _open(
      tester,
      _signedIn(
        const ['account.manage'],
        people: const {
          'account:ana': {
            'id': 'ana',
            'name': 'ana',
            'label': 'ana',
            'groups': ['analysts'],
          },
        },
      ),
      '/profile?person_id=account%3Aana',
    );
    expect(_title(tester), 'ana');
    expect(_fact('Username', 'ana'), findsOneWidget);
    expect(_fact('Last seen', 'Has not signed in'), findsOneWidget);
    expect(_fact('Account', 'disabled'), findsOneWidget);
    for (final absent in ['First name', 'Last name', 'Email']) {
      expect(_fact(absent), findsNothing, reason: absent);
    }
  });

  testWidgets('one\'s own page shows what the directory gives', (tester) async {
    await _open(
      tester,
      _signedIn(
        const [],
        people: const {
          'person:op-1': {
            'id': 'op-1',
            'name': 'operator',
            'label': 'Operator One',
            'email': 'one@example.org',
            'groups': <String>[],
          },
        },
      ),
      '/profile',
    );
    expect(_title(tester), 'Operator One');
    expect(_fact('Email', 'one@example.org'), findsOneWidget);
    expect(_fact('Access expires'), findsOneWidget);
  });

  test('the profile an API key that does not end reads has no end', () {
    final profile = UserSessionSummary.fromJson(const {
      'person_id': 'account:bot',
      'name': 'bot',
      'groups': <String>[],
      'operations': <Object>[],
    });
    expect(profile.expiresAt, isNull);
  });

  testWidgets('a gateway that does not know the question leaves one\'s own '
      'page as the session has it', (tester) async {
    await _open(tester, _signedIn(const []), '/profile');
    expect(_title(tester), 'Operator One');
    expect(_fact('Username', 'operator'), findsOneWidget);
    expect(_fact('Email'), findsNothing);
    expect(find.textContaining('knows no more'), findsNothing);
  });

  testWidgets('the tester asks the access policy about the person', (
    tester,
  ) async {
    final requests = <http.Request>[];
    await _open(
      tester,
      _signedIn(const ['access.read'], requests: requests),
      '/profile?tab=permissions',
    );
    await tester.enterText(
      find.byKey(const ValueKey('permission-action')),
      'mission.read',
    );
    await tester.tap(find.byKey(const ValueKey('permission-check')));
    await tester.pumpAndSettle();
    final asked = requests.lastWhere(
      (request) => request.url.path == '/v1/user/access/check',
    );
    expect(asked.url.queryParameters, {
      'subject': 'person:op-1',
      'action': 'mission.read',
      'resource': '*',
    });
    expect(
      find.text('Allowed by global, rule 2, role reader.'),
      findsOneWidget,
    );
  });

  testWidgets('without access.read the tester says what it takes', (
    tester,
  ) async {
    await _open(tester, _signedIn(const []), '/profile?tab=permissions');
    expect(find.byKey(const ValueKey('permission-check')), findsNothing);
    expect(find.textContaining('takes access.read'), findsOneWidget);
  });
}
