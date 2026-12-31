import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/oo_freshness.dart';

import 'account_sign_in_fake.dart' show offered;

import 'package:guatiao/wire.dart' show dartToWire;

import 'pools_test.dart' show account;
import 'work_views_test.dart' show openAt;

/// Unix seconds the tests' clock stands at.
const _now = 1_800_000_000.0;

/// What the gateway holds: two accounts of the pool `team`, its record and one more pool's.
class _Gateway {
  _Gateway({this.config = const ['config.read', 'config.manage']});

  final List<String> config;

  /// What the gateway signs in to, and the accounts beyond alpha and beta.
  Map<String, Object?> offers = offered();
  final others = <Map<String, Object?>>[];

  final writes = <http.Request>[];

  final record = <String, Object?>{
    'handler': 'claude',
    'operations': ['G'],
    'strategy': 'headroom',
    'account': {
      'alpha': {'kind': 'harness-login'},
      'beta': {'kind': 'harness-login'},
    },
  };

  List<Map<String, Object?>> get accounts => [
    {
      ...account('alpha', used: 250, max: 2),
      'login': {
        'stations': ['station-a'],
        'requests': <Object?>[],
        'failures': 0,
      },
      'usage_read': {
        'requested_at': _now - 300,
        'answered_at': _now - 240,
        'result': 'read',
      },
    },
    {
      ...account('beta'),
      'login': {
        'stations': <String>[],
        'needs_person': 'the login was refused as expired',
        'expires_at': _now - 3600,
        'requests': <Object?>[],
        'failures': 3,
      },
      'usage_read': {
        'requested_at': _now - 300,
        'answered_at': _now - 120,
        'result': 'not read: refused',
      },
    },
  ];

  Future<MissionBoard> signedIn() async {
    final forms = jsonDecode(
      File('assets/record_forms.json').readAsStringSync(),
    ) as Map<String, dynamic>;
    final board = MissionBoard(
      apiOrigin: Uri.parse('https://oo.example'),
      pollInterval: null,
      client: MockClient((request) async {
        final path = request.url.path;
        if (path == '/v1/auth/login') {
          return http.Response(jsonEncode({'token': 'user-token'}), 201);
        }
        if (request.method != 'GET') {
          writes.add(request);
          if (path.startsWith('/v1/user/roster/')) {
            return http.Response(jsonEncode({'revision': '2'}), 200);
          }
          return http.Response('', path.endsWith('/rename') ? 204 : 202);
        }
        if (path == '/v1/user/sign-in/services') {
          return http.Response.bytes(dartToWire(offers), 200);
        }
        if (path.endsWith('/pools') && path.contains('/operations/')) {
          return http.Response(
            jsonEncode({
              'operation_id': 'G',
              'accounts': [...accounts, ...others],
            }),
            200,
          );
        }
        return http.Response(switch (path) {
          '/v1/board' || '/v1/missions' || '/v1/user/audit' => '[]',
          '/v1/stations' => jsonEncode({
            'headquarters_station': null,
            'stations': <Object?>[],
          }),
          '/v1/user/roster/pools' => jsonEncode({
            'kind': 'pools',
            'revision': '1',
            'writable': true,
            'records': [
              {'key': 'team', 'definition': record, 'revision': '1'},
              {
                'key': 'spare',
                'definition': {
                  'handler': 'claude',
                  'account': {
                    'one': {'kind': 'harness-login'},
                  },
                },
                'revision': '1',
              },
            ],
          }),
          '/v1/user/roster/pools/schema' => jsonEncode(forms['pools']),
          '/v1/user/profile' => jsonEncode({
            'person_id': 'operator-007',
            'name': 'operator',
            'display_name': null,
            'groups': <Object?>[],
            'expires_at': 1_900_000_000,
            'operations': [
              {
                'operation_id': 'G',
                'actions': ['mission.read', 'pool.read', 'pool.manage'],
              },
            ],
            'config': {'pools': config},
            'roster': <Object?>[],
            'stations': <Object?>[],
          }),
          _ => throw StateError('unexpected request to $path'),
        }, 200);
      }),
    );
    await board.login('operator', 'secret');
    return board;
  }
}

const _sizes = [('phone', Size(360, 740)), ('wide', Size(1280, 900))];

void main() {
  setUp(() {
    ooClock = () =>
        DateTime.fromMillisecondsSinceEpoch((_now * 1000).round(), isUtc: true);
    addTearDown(() => ooClock = DateTime.now);
  });

  Future<_Gateway> open(
    WidgetTester tester, {
    String at = '/pools',
    Size size = const Size(1280, 900),
    _Gateway? gateway,
  }) async {
    final fake = gateway ?? _Gateway();
    final board = await fake.signedIn();
    addTearDown(board.dispose);
    await openAt(tester, board, at, size: size);
    return fake;
  }

  /// Picks [entry] of the row menu [menu], unfolding the row on a phone.
  Future<void> choose(
    WidgetTester tester,
    String menu,
    String entry, {
    String? unfold,
  }) async {
    if (unfold != null) {
      await tester.tap(find.byTooltip('More about $unfold'));
      await tester.pumpAndSettle();
    }
    final button = find.byKey(ValueKey(menu));
    await tester.ensureVisible(button);
    await tester.pumpAndSettle();
    await tester.tap(button);
    await tester.pumpAndSettle();
    await tester.tap(find.text(entry).last);
    await tester.pumpAndSettle();
  }

  for (final (name, size) in _sizes) {
    final phone = name == 'phone';

    testWidgets('logins say their state, what is left and when checked, at '
        '$name width', (tester) async {
      await open(tester, size: size);
      expect(find.text('Logins'), findsOneWidget);
      expect(find.text('Pools'), findsOneWidget);
      expect(find.text('Usage'), findsOneWidget);
      expect(find.text('Configuration'), findsOneWidget);
      expect(find.text('alpha'), findsOneWidget);
      expect(find.textContaining('75% left'), findsOneWidget);
      expect(find.textContaining('Checked 4 min ago'), findsOneWidget);
      expect(find.textContaining('Check failed 2 min ago'), findsOneWidget);
      expect(find.textContaining('Needs you to sign in'), findsOneWidget);
      // When a login ends is said only where a person must act, on the card
      // once it is unfolded.
      if (phone) {
        await tester.tap(find.byTooltip('More about beta'));
        await tester.pumpAndSettle();
      }
      expect(find.textContaining('Ended 1 h ago'), findsOneWidget);
      expect(tester.takeException(), isNull);
    });

    testWidgets('a login is renamed from its menu at $name width', (
      tester,
    ) async {
      final gateway = await open(tester, size: size);
      await choose(
        tester,
        'login-menu-team/alpha',
        'Rename',
        unfold: phone ? 'alpha' : null,
      );
      await tester.enterText(find.byKey(const Key('account-name')), 'gamma');
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      final write = gateway.writes.single;
      expect(write.method, 'POST');
      expect(write.url.path, '/v1/user/pools/team/alpha/rename');
      expect(jsonDecode(write.body), {'account': 'gamma'});
      expect(tester.takeException(), isNull);
    });

    testWidgets('a pool says its logins and who may use it, at $name width', (
      tester,
    ) async {
      await open(tester, at: '/pools?tab=pools', size: size);
      expect(find.text('team'), findsOneWidget);
      expect(find.text('spare'), findsOneWidget);
      expect(find.textContaining('2 logins'), findsOneWidget);
      expect(find.textContaining('1 login'), findsOneWidget);
      expect(find.textContaining('Every Operation'), findsOneWidget);
      expect(tester.takeException(), isNull);
    });

    testWidgets('a pool is edited to serve M and the Stations too, at $name '
        'width', (tester) async {
      final gateway = await open(tester, at: '/pools?tab=pools', size: size);
      await choose(
        tester,
        'pool-menu-team',
        'Edit',
        unfold: phone ? 'team' : null,
      );
      expect(
        find.text('M and the Stations\' charges cannot use this pool.'),
        findsOneWidget,
      );
      await tester.tap(find.text('Also M and the Stations\' own charges'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      final write = gateway.writes.single;
      expect(write.method, 'PUT');
      expect(write.url.path, '/v1/user/roster/pools/team');
      expect(write.headers['if-match'], '"1"');
      expect(jsonDecode(write.body), {
        ...gateway.record,
        'outside_operations': true,
      });
      expect(tester.takeException(), isNull);
    });
  }

  testWidgets('a login moves to another pool of its handler', (tester) async {
    final gateway = await open(tester);
    await choose(tester, 'login-menu-team/alpha', 'Move to another pool');
    await tester.tap(find.text('spare').last);
    await tester.pumpAndSettle();
    expect(gateway.writes.single.url.path, '/v1/user/pools/team/alpha/rename');
    expect(jsonDecode(gateway.writes.single.body), {'pool': 'spare'});
  });

  testWidgets('a login is signed in again from its menu', (tester) async {
    await open(tester);
    await tester.tap(find.byKey(const ValueKey('login-menu-team/alpha')));
    await tester.pumpAndSettle();
    // beta's row has a button of the same words: the menu's entry is a TextButton.
    await tester.tap(find.widgetWithText(TextButton, 'Sign in again'));
    await tester.pumpAndSettle();
    expect(find.text('Sign in to alpha'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('a login is signed in again from its Edit', (tester) async {
    await open(tester);
    await choose(tester, 'login-menu-team/alpha', 'Edit');
    await tester.tap(find.byKey(const Key('account-edit-sign-in')));
    await tester.pumpAndSettle();
    expect(find.text('Sign in to alpha'), findsOneWidget);
    expect(find.byKey(const Key('account-edit-sign-in')), findsNothing);
    expect(tester.takeException(), isNull);
  });

  testWidgets('a login of another handler\'s name is signed in again to the '
      'service that gives it one', (tester) async {
    final gateway = _Gateway();
    (gateway.offers['services']! as List<Object?>).add({
      'id': 'grok',
      'title': 'Grok',
      'handlers': ['acp'],
      'methods': [
        {
          'id': 'device',
          'title': 'Device code',
          'steps': ['open_url', 'user_code'],
          'inputs': <String, Object?>{},
          'keeps': 'login',
          'stations': ['station-a'],
        },
      ],
      'unavailable': <Object?>[],
    });
    gateway.others.add({...account('gamma'), 'handler': 'acp'});
    await open(tester, gateway: gateway);
    expect(find.text('Grok'), findsWidgets);
    await choose(tester, 'login-menu-team/gamma', 'Edit');
    await tester.tap(find.byKey(const Key('account-edit-sign-in')));
    await tester.pumpAndSettle();
    expect(find.text('Sign in to gamma'), findsOneWidget);
    expect(find.text('Device code'), findsWidgets);
    expect(tester.takeException(), isNull);
  });

  testWidgets('a login no server signs in says why, in Edit and in its menu', (
    tester,
  ) async {
    final gateway = _Gateway()
      ..others.add({...account('gamma'), 'handler': 'antigravity'});
    await open(tester, gateway: gateway);
    await choose(tester, 'login-menu-team/gamma', 'Edit');
    final why = find.textContaining('uses the login of the machine');
    expect(why, findsOneWidget);
    expect(find.byKey(const Key('account-edit-sign-in')), findsNothing);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(why, findsNothing);
    final menu = find.byKey(const ValueKey('login-menu-team/gamma'));
    await tester.ensureVisible(menu);
    await tester.tap(menu);
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(TextButton, 'Sign in again'));
    await tester.pumpAndSettle();
    expect(why, findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('a removed login is forgotten, then left out of its pool', (
    tester,
  ) async {
    final gateway = await open(tester);
    await choose(tester, 'login-menu-team/alpha', 'Remove');
    expect(find.textContaining('only forgotten here'), findsOneWidget);
    // The removal's button takes no press for its first half second.
    await tester.pump(const Duration(milliseconds: 600));
    await tester.tap(find.text('Remove').last);
    await tester.pumpAndSettle();
    expect(
      [for (final write in gateway.writes) write.method],
      ['DELETE', 'PUT'],
    );
    expect(
      gateway.writes.first.url.path,
      '/v1/user/operations/G/pools/team/alpha/login',
    );
    expect(jsonDecode(gateway.writes.last.body)['account'], {
      'beta': {'kind': 'harness-login'},
    });
  });

  testWidgets('runs at once and priority are set on a login', (tester) async {
    final gateway = await open(tester);
    await choose(tester, 'login-menu-team/alpha', 'Edit');
    await tester.enterText(find.byKey(const Key('account-edit-runs')), '3');
    await tester.enterText(find.byKey(const Key('account-edit-priority')), '5');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    final write = gateway.writes.single;
    expect(write.url.path, '/v1/user/roster/pools/team');
    expect(jsonDecode(write.body)['account']['alpha'], {
      'kind': 'harness-login',
      'max_concurrent': 3,
      'priority': 5,
    });
  });

  testWidgets('a login is turned off from its menu', (tester) async {
    final gateway = await open(tester);
    await choose(tester, 'login-menu-team/alpha', 'Turn off');
    final write = gateway.writes.single;
    expect(write.url.path, '/v1/user/roster/pools/team');
    expect(jsonDecode(write.body)['account']['alpha'], {
      'kind': 'harness-login',
      'off': true,
    });
  });

  testWidgets('a pool is renamed and removed from its menu', (tester) async {
    final gateway = await open(tester, at: '/pools?tab=pools');
    await choose(tester, 'pool-menu-team', 'Rename');
    await tester.enterText(find.byKey(const Key('account-name')), 'crew');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(gateway.writes.single.url.path, '/v1/user/pools/team/rename');
    expect(jsonDecode(gateway.writes.single.body), {'to': 'crew'});

    await choose(tester, 'pool-menu-spare', 'Remove');
    await tester.pump(const Duration(milliseconds: 600));
    await tester.tap(find.text('Remove').last);
    await tester.pumpAndSettle();
    expect(gateway.writes.last.method, 'DELETE');
    expect(gateway.writes.last.url.path, '/v1/user/roster/pools/spare');
  });

  testWidgets('who may not change the records gets no menu to', (tester) async {
    await open(
      tester,
      at: '/pools?tab=pools',
      gateway: _Gateway(config: const ['config.read']),
    );
    expect(find.text('team'), findsOneWidget);
    expect(find.byKey(const ValueKey('pool-menu-team')), findsNothing);
  });

  testWidgets('a tab is kept in the address', (tester) async {
    await open(tester);
    expect(find.textContaining('75% left'), findsOneWidget);
    await tester.tap(find.text('Usage'));
    await tester.pumpAndSettle();
    expect(find.textContaining('tokens today'), findsWidgets);
    await tester.tap(find.text('Pools'));
    await tester.pumpAndSettle();
    expect(find.text('spare'), findsOneWidget);
  });
}
