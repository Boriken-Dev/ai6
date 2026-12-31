import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/access/access_api.dart';
import 'package:outer_office/assistant/assistant_panel.dart';
import 'package:outer_office/assistant/assistant_view.dart';
import 'package:outer_office/controls/mission_actions.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/routes/oo_route.dart';
import 'package:outer_office/routes/oo_router.dart';
import 'package:outer_office/shell/oo_shell.dart';
import 'package:outer_office/tasks/tasks_models.dart';
import 'package:outer_office/wire/vocabularies.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// The Operation actions the gateway's own access rules declare.
List<String> _declaredActions() {
  final rust = File('../../crates/ai6/src/directorates/m/access/mod.rs')
      .readAsStringSync();
  final list = rust.substring(rust.indexOf('pub const OPERATION_ACTIONS'));
  return [
    for (final word in RegExp(
      '"([a-z_.]+)"',
    ).allMatches(list.substring(0, list.indexOf('];'))))
      word.group(1)!,
  ];
}

Map<String, Object?> _catalog() => (jsonDecode(
  File(
    '../../crates/universal-exports/src/moneypenny/a2ui/ai6_views_catalog.json',
  ).readAsStringSync(),
) as Map).cast<String, Object?>();

/// The gateway's catalog with a component, a kind of chart and a kind of graph node that the
/// app has never heard of.
Map<String, Object?> _newerCatalog() {
  final catalog = _catalog();
  final components = catalog['components']! as Map;
  components['Ai6Gauge'] = {
    'type': 'object',
    'allOf': [
      {
        r'$ref': r'https://a2ui.org/specification/v1_0/common_types.json#/$defs/ComponentCommon',
      },
      {
        'type': 'object',
        'properties': {
          'component': {'const': 'Ai6Gauge'},
          'reading': {'type': 'number'},
          'unit': {'type': 'string'},
        },
        'required': ['component', 'reading'],
      },
    ],
    'unevaluatedProperties': false,
  };
  for (final parent in ['Ai6View', 'Column', 'Row']) {
    ((components[parent] as Map)['allowedChildren'] as List).add('Ai6Gauge');
  }
  final defs = catalog[r'$defs']! as Map;
  ((defs['anyComponent'] as Map)['oneOf'] as List).add({
    r'$ref': '#/components/Ai6Gauge',
  });
  final chart = (components['Ai6Chart'] as Map)['allOf'] as List;
  final drawings = ((chart.last as Map)['properties'] as Map)['chart'] as Map;
  (drawings['enum'] as List).add('radar');
  final kinds =
      ((defs['GraphNode'] as Map)['properties'] as Map)['kind'] as Map;
  (kinds['enum'] as List).add('satellite');
  return catalog;
}

Map<String, Object?> _view(List<Map<String, Object?>> blocks) => {
  'messages': [
    {
      'version': '1.0',
      'createSurface': {
        'surfaceId': 'versions',
        'catalogId': 'dev.coqui.ai6/views/1.0',
        'components': [
          {
            'id': 'root',
            'component': 'Ai6View',
            'title': 'Readings',
            'children': [for (final block in blocks) block['id']],
          },
          ...blocks,
        ],
      },
    },
  ],
};

/// A gateway that answers [served] at its path and 404 to what an older one does not have.
class _Gateway {
  _Gateway(this.served);

  final Map<String, Object?> served;
  final asked = <String>[];

  Future<MissionBoard> signIn() async {
    SharedPreferences.setMockInitialValues({});
    final board = MissionBoard(
      apiOrigin: Uri.parse('https://oo.example'),
      pollInterval: null,
      client: MockClient((request) async {
        final path = request.url.path;
        asked.add(path);
        if (path == '/v1/auth/login') {
          return http.Response(jsonEncode({'token': 'user-token'}), 201);
        }
        if (served[path] case final Object body) {
          return http.Response.bytes(utf8.encode(jsonEncode(body)), 200);
        }
        if (path == '/v1/user/schemas' || path == '/v1/user/view-catalog') {
          return http.Response('{"error":{"message":"not found"}}', 404);
        }
        return http.Response('[]', 200);
      }),
    );
    addTearDown(board.dispose);
    addTearDown(board.logout);
    await board.login('operator', 'secret');
    await Future<void>.delayed(Duration.zero);
    return board;
  }
}

String? _block(String action, Iterable<String> held) => actionBlock(
  action,
  held: held.toSet(),
  operationScope: true,
  cap: held.toSet(),
);

Future<void> _show(WidgetTester tester, Object? view) async {
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: SingleChildScrollView(child: AssistantViewCard(json: view)),
      ),
    ),
  );
  await tester.pumpAndSettle();
}

/// The app in demo mode at the web location [location].
Future<void> _demoAt(
  WidgetTester tester,
  String location, {
  List<RunSummary>? runs,
}) async {
  tester.view.physicalSize = const Size(1400, 900);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  tester.binding.platformDispatcher.defaultRouteNameTestValue = location;
  addTearDown(tester.binding.platformDispatcher.clearDefaultRouteNameTestValue);
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    demo: true,
    pollInterval: null,
  );
  addTearDown(board.dispose);
  if (runs != null) board.runs = runs;
  await tester.pumpWidget(OuterOfficeApp(board: board, desktopWindows: false));
  await tester.pumpAndSettle();
}

const _gauge = {
  'id': 'gauge',
  'component': 'Ai6Gauge',
  'reading': 42,
  'unit': 'knots',
};
const _radar = {
  'id': 'radar',
  'component': 'Ai6Chart',
  'chart': 'radar',
  'series': [
    {
      'name': 'sweep',
      'points': [
        {'x': 'north', 'y': 3},
      ],
    },
  ],
};
const _graph = {
  'id': 'graph',
  'component': 'Ai6Graph',
  'nodes': [
    {'id': 'n1', 'label': 'Relay one', 'kind': 'satellite'},
  ],
  'edges': <Object>[],
};
const _text = {'id': 'text', 'component': 'Ai6Text', 'markdown': 'still here'};

void main() {
  test('an Operation role can hold every action the gateway lets it hold', () {
    final declared = _declaredActions();
    expect(declared, contains('mission.delete'));
    for (final action in declared) {
      expect(_block(action, declared), isNull, reason: action);
    }
    expect(_block('station.enroll', ['station.enroll']), isNotNull);
  });

  group('the app is older than its gateway', () {
    test('an action the gateway declares is one a role can hold', () async {
      const newer = 'mission.teleport';
      expect(_block(newer, [newer]), isNotNull);
      final gateway = _Gateway({
        '/v1/user/schemas': {
          'type': 'object',
          'properties': {
            'operation_actions': {
              'type': 'string',
              'enum': ['mission.read', newer],
            },
            'a_list_the_app_has_no_use_for': {
              'type': 'string',
              'enum': ['x'],
            },
          },
        },
      });
      final board = await gateway.signIn();
      expect(_block(newer, [newer]), isNull);
      await board.logout();
      expect(_block(newer, [newer]), isNotNull, reason: 'signed out of it');
    });

    test('a state the gateway lets a control take enables it here', () async {
      String? resume(String state) => missionControls(
        state: state,
        permitted: true,
      ).singleWhere((option) => option.action == 'resume').unavailable;
      expect(resume('hibernating'), isNotNull);
      expect(resume('parked'), isNull);
      final gateway = _Gateway({
        '/v1/user/schemas': {
          'type': 'object',
          'properties': {
            'resume_states': {
              'type': 'string',
              'enum': ['parked', 'hibernating'],
            },
            'report_filers': {
              'type': 'string',
              'enum': ['person', 'drone'],
              'x-enum-labels': {'person': 'A person', 'drone': 'A drone'},
            },
          },
        },
      });
      final board = await gateway.signIn();
      expect(resume('hibernating'), isNull);
      expect(Vocabularies.current.reportFilers.label('drone'), 'A drone');
      await board.logout();
      expect(resume('hibernating'), isNotNull, reason: 'signed out of it');
      expect(Vocabularies.current.reportFilers.label('probe'), 'A probe');
    });

    test('a status or an outcome it does not know is said as it came', () {
      expect(proposalStatus('archived').word, 'archived');
      expect(proposalStatus('pending').word, 'Waiting for you');
      final confirmed = ProposalConfirmed.fromJson({
        'status': 'deferred',
        'proposal': {
          'id': 'p',
          'origin': {'kind': 'key', 'id': 'k'},
          'card': <String, Object?>{},
          'exposed': false,
          'status': 'pending',
          'digest': 'd',
        },
      });
      expect(confirmed.status, isNull);
      expect(confirmed.word, 'deferred');
    });

    testWidgets(
      'a component, a chart and a kind of node it cannot draw show as they came',
      (tester) async {
        final gateway = _Gateway({'/v1/user/view-catalog': _newerCatalog()});
        await tester.runAsync(gateway.signIn);
        expect(gateway.asked, contains('/v1/user/view-catalog'));
        await _show(tester, _view([_gauge, _radar, _graph, _text]));
        expect(find.text('View refused'), findsNothing);
        expect(find.textContaining('Ai6Gauge'), findsOneWidget);
        expect(find.text('42'), findsOneWidget);
        expect(find.text('knots'), findsOneWidget);
        expect(find.text('radar'), findsOneWidget);
        expect(find.textContaining('north'), findsOneWidget);
        expect(find.text('Relay one'), findsOneWidget);
        expect(
          find.textContaining('still here', findRichText: true),
          findsOneWidget,
        );
        expect(tester.takeException(), isNull);
      },
    );

    testWidgets('a view on screen is drawn again when the catalog comes', (
      tester,
    ) async {
      await _show(tester, _view([_gauge, _text]));
      expect(find.text('View refused'), findsOneWidget);
      final gateway = _Gateway({'/v1/user/view-catalog': _newerCatalog()});
      await tester.runAsync(gateway.signIn);
      await tester.pumpAndSettle();
      expect(find.text('View refused'), findsNothing);
      expect(find.text('knots'), findsOneWidget);
    });

    test('a word it does not know stays in a link as it came', () {
      for (final link in [
        'app:/missions?state=failed,archived',
        'app:/missions?sort=urgency',
        'app:/runs?state=archived',
        'app:/operations?operation_id=G&tab=billing',
        'app:/system_settings?section=weather',
      ]) {
        expect(OoRoute.parseUri(link).toUri(), link);
      }
      expect(
        () => OoRoute.parseUri('app:/missions?operation_id=G&subtree=yes'),
        throwsFormatException,
      );
    });

    testWidgets('a state it does not know is on the board as it came', (
      tester,
    ) async {
      await _demoAt(
        tester,
        '/missions',
        runs: const [
          RunSummary(
            operationId: 'G',
            missionId: 'g-archived',
            runId: 's-g-archived',
            state: 'archived',
            sequence: 1,
          ),
        ],
      );
      expect(tester.takeException(), isNull);
      expect(find.text('archived  1'), findsOneWidget, reason: 'its count');
    });

    testWidgets('a page opens at a tab, section or order it does not have', (
      tester,
    ) async {
      for (final page in OoPage.values) {
        for (final field in ['tab', 'section', 'sort', 'kind']) {
          if (routeWords(page, field).length < 2) continue;
          final location = '/${page.id}?$field=from-tomorrow';
          await _demoAt(tester, location);
          expect(tester.takeException(), isNull, reason: location);
          expect(find.byType(ErrorWidget), findsNothing, reason: location);
          // A link's words are its author's, not the gateway's: only the filter a person
          // can remove says them.
          final word = find.textContaining('from-tomorrow');
          expect(
            find
                .descendant(of: find.byType(InputChip), matching: word)
                .evaluate()
                .length,
            word.evaluate().length,
            reason: location,
          );
          expect(find.text(unknownLinkNotice), findsNothing, reason: location);
          await tester.pumpWidget(const SizedBox());
        }
      }
    });
  });

  group('the app is newer than its gateway', () {
    test('without the routes it goes on with its own lists', () async {
      final gateway = _Gateway(const {});
      await gateway.signIn();
      expect(
        gateway.asked,
        containsAll(['/v1/user/schemas', '/v1/user/view-catalog']),
      );
      for (final action in _declaredActions()) {
        expect(_block(action, [action]), isNull, reason: action);
      }
    });

    test(
      'a list the gateway does not have is the one it was built with',
      () async {
        final gateway = _Gateway({
          '/v1/user/schemas': {
            'type': 'object',
            'properties': {
              'board_states': {
                'type': 'string',
                'enum': ['queued', 'working', 'done'],
              },
              'operation_actions': 'not a schema',
            },
          },
        });
        await gateway.signIn();
        expect(_block('mission.delete', ['mission.delete']), isNull);
      },
    );

    testWidgets('without the catalog a view is drawn by the one it has', (
      tester,
    ) async {
      final gateway = _Gateway({
        '/v1/user/view-catalog': {'catalogId': 7},
      });
      await tester.runAsync(gateway.signIn);
      await _show(tester, _view([_text]));
      expect(find.text('View refused'), findsNothing);
      expect(
        find.textContaining('still here', findRichText: true),
        findsOneWidget,
      );
    });
  });
}
