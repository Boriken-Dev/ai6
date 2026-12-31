import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/roster/record_editor.dart';

/// A gateway's roster over one record, and the editor of that record, for tests that open a record
/// and save it.
final recordForms = jsonDecode(
  File('assets/record_forms.json').readAsStringSync(),
) as Map<String, dynamic>;

http.Response jsonReply(Object? body, [int status = 200]) => http.Response(
  jsonEncode(body),
  status,
  headers: {'content-type': 'application/json'},
);

/// Opens what the section [id] of a form keeps behind "More settings", when it is closed. A section
/// that has nothing there is left as it is; with [required], it fails the test.
Future<void> openMore(
  WidgetTester tester,
  String id, {
  bool required = false,
}) async {
  final more = find.byKey(Key('form-more-$id'));
  if (!required && more.evaluate().isEmpty) return;
  if (tester.widget<ExpansionTile>(more).controller!.isExpanded) return;
  await tester.ensureVisible(more);
  await tester.pumpAndSettle();
  await tester.tap(more);
  await tester.pumpAndSettle();
}

/// What the Stations report: providers with settings, one that takes none, account kinds.
const reportedProviders = <String, Object?>{
  'hosts': ['station-a'],
  'differs': <String>[],
  'providers': [
    {
      'id': 'claude',
      'name': 'Claude Code',
      'kinds': ['ai6_agent_handler'],
      'hosts': ['station-a'],
      'schema': {
        'type': 'object',
        'properties': {
          'allowed_tools': {
            'type': 'array',
            'items': {'type': 'string'},
            'title': 'Allowed tools',
            'x-section': 'agent',
          },
          'program': {
            'type': 'string',
            'title': 'Program',
            'x-section': 'station',
          },
        },
      },
    },
    {
      'id': 'codex',
      'name': 'Codex',
      'kinds': ['ai6_agent_handler'],
      'hosts': ['station-a'],
    },
    {
      'id': 'ssh',
      'name': 'SSH',
      'kinds': ['host_exec'],
      'hosts': ['station-a'],
      'schema': {
        'type': 'object',
        'properties': {
          'keepalive_secs': {'type': 'integer', 'title': 'Keepalive'},
        },
      },
    },
    {
      'id': 'qemu',
      'name': 'QEMU',
      'kinds': ['host_exec'],
      'hosts': ['station-a'],
      'schema': {
        'type': 'object',
        'properties': {
          'image': {'type': 'string', 'title': 'Disk image'},
        },
      },
    },
    {
      'id': 'file',
      'name': 'File',
      'kinds': ['guacara_secrets'],
      'hosts': ['station-a'],
      'schema': {
        'type': 'object',
        'properties': {
          'root': {'type': 'string', 'title': 'Root directory'},
        },
      },
    },
    {
      'id': 'vault',
      'name': 'Vault',
      'kinds': ['guacara_secrets'],
      'hosts': ['station-a'],
      'schema': {
        'type': 'object',
        'properties': {
          'address': {'type': 'string', 'title': 'Address'},
          'token': {'type': 'string', 'title': 'Token', 'x-sensitive': true},
        },
      },
    },
    {
      'id': 'other',
      'name': 'Other',
      'kinds': ['guacara_secrets'],
      'hosts': ['station-a'],
      'schema': {
        'type': 'object',
        'properties': {
          'region': {'type': 'string', 'title': 'Region'},
          'token': {'type': 'string', 'title': 'Token', 'x-sensitive': true},
        },
      },
    },
    {
      'id': 'github',
      'name': 'GitHub',
      'kinds': ['ai6_source'],
      'hosts': ['station-a'],
      'schema': {
        'type': 'object',
        'properties': {
          'repo': {'type': 'string', 'title': 'Repository'},
        },
      },
    },
    {
      'id': 'anthropic_accounts',
      'name': 'Anthropic accounts',
      'kinds': ['account_provider'],
      'hosts': ['station-a'],
      'account_kinds': [
        {
          'id': 'anthropic-api-key',
          'title': 'Anthropic API key',
          'settings': {
            'type': 'object',
            'properties': {
              'base_url': {'type': 'string', 'title': 'Address'},
              'api_key': {
                'type': 'string',
                'title': 'Key',
                'x-sensitive': true,
              },
            },
          },
        },
      ],
    },
    {
      'id': 'other_accounts',
      'name': 'Other accounts',
      'kinds': ['account_provider'],
      'hosts': ['station-a'],
      'account_kinds': [
        {
          'id': 'test-gateway',
          'title': 'Gateway',
          'settings': {
            'type': 'object',
            'properties': {
              'region': {'type': 'string', 'title': 'Region'},
            },
          },
        },
      ],
    },
  ],
};

/// One record in the gateway's hands.
class Roster {
  Roster(this.id, Map<String, Object?> stored)
    : records = {id: Map<String, dynamic>.from(stored)};

  final String id;
  final Map<String, Map<String, dynamic>> records;

  /// Refuses the next write, once.
  bool refuseNext = false;

  http.Response answer(http.Request request) {
    final parts = request.url.pathSegments;
    final kind = parts[3];
    if (parts.length == 5 && parts[4] == 'schema') {
      return jsonReply(recordForms[kind]);
    }
    if (parts.length == 4) {
      return jsonReply({
        'kind': kind,
        'revision': '12',
        'writable': true,
        'records': [
          for (final entry in records.entries)
            if (entry.key.startsWith('$kind/'))
              {
                'key': entry.key.substring(kind.length + 1),
                'definition': entry.value,
                'revision': 'r1',
              },
        ],
      });
    }
    if (refuseNext) {
      refuseNext = false;
      return jsonReply({'refused': 'not now', 'findings': <Object?>[]}, 422);
    }
    records['$kind/${parts[4]}'] = (jsonDecode(request.body) as Map)
        .cast<String, dynamic>();
    return jsonReply({'revision': '13'});
  }
}

MissionBoard boardOver(
  Roster roster, {
  Map<String, Object?> providers = reportedProviders,
  List<UserOperationAccess> operations = const [],
  Map<String, Object?> replies = const {},
}) {
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    pollInterval: null,
    client: MockClient((request) async {
      if (request.url.path.startsWith('/v1/user/roster/')) {
        return roster.answer(request);
      }
      if (request.url.path == '/v1/user/providers') {
        return jsonReply(providers);
      }
      if (replies[request.url.path] case final reply?) return jsonReply(reply);
      if (request.url.path == '/v1/user/models') return jsonReply(const []);
      return http.Response('[]', 200);
    }),
  );
  board.accessToken = 'operator-token';
  board.loading = false;
  board.userSession = UserSessionSummary(
    personId: 'operator-007',
    name: 'operator-007',
    displayName: null,
    groups: const [],
    expiresAt: 1e12,
    operations: operations,
    roster: const ['roster.read', 'roster.manage'],
    config: const {},
  );
  board.stationBoard = StationBoardSummary.fromJson({
    'headquarters_station': 'station-a',
    'stations': [
      {
        'station_id': 'station-a',
        'healthy': true,
        'headquarters': true,
        'seen': 1000,
        'roles': ['control', 'execution'],
        'running': 0,
        'capacity': 4,
        'operations': <String>[],
        'handlers': ['claude', 'codex'],
        'config': {'revision': '13'},
      },
    ],
  });
  return board;
}

Finder fieldAt(String path) => find.byKey(Key('form-field-$path'));

Future<void> typeInto(WidgetTester tester, String path, String text) async {
  // A provider's field is at its own name in the old forms, and under its owner in the new.
  for (final candidate in path.split('|')) {
    if (fieldAt(candidate).evaluate().isNotEmpty) {
      path = candidate;
      break;
    }
  }
  if (fieldAt(path).evaluate().isEmpty) {
    final keys = [
      for (final element
          in find.byWidgetPredicate((widget) => widget.key is Key).evaluate())
        if (element.widget.key.toString().contains('form-field-'))
          element.widget.key.toString(),
    ];
    fail('no field $path among $keys');
  }
  await tester.ensureVisible(fieldAt(path));
  await tester.pumpAndSettle();
  await tester.enterText(
    find.descendant(
      of: fieldAt(path),
      matching: find.byType(EditableText),
      matchRoot: true,
    ),
    text,
  );
  await tester.pumpAndSettle();
}

Future<void> chooseIn(WidgetTester tester, String path, String label) async {
  await tester.ensureVisible(fieldAt(path));
  await tester.tap(fieldAt(path));
  await tester.pumpAndSettle();
  await tester.tap(find.text(label).last);
  await tester.pumpAndSettle();
}

/// Opens the editor of the record `k` of `kind`, held by a roster that has `stored`.
Future<Roster> openRecord(
  WidgetTester tester,
  String kind,
  Map<String, Object?> stored, {
  Map<String, Object?> providers = reportedProviders,
  List<UserOperationAccess> operations = const [],
  Map<String, Object?> replies = const {},
  Size size = const Size(1000, 2400),
}) async {
  final roster = Roster('$kind/k', stored);
  final board = boardOver(
    roster,
    providers: providers,
    operations: operations,
    replies: replies,
  );
  addTearDown(board.dispose);
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: Builder(
          builder: (context) => TextButton(
            onPressed: () => showRecordEditor(
              context,
              board: board,
              kind: kind,
              recordKey: 'k',
            ),
            child: const Text('open'),
          ),
        ),
      ),
    ),
  );
  await tester.tap(find.text('open'));
  await tester.pumpAndSettle();
  return roster;
}
