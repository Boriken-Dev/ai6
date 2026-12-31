import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:caney/shell.dart' show ChoiceStrip, ShellDialog;
import 'package:caney_forms/caney_forms.dart' show CaneyForm;
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/forms/form_model.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/roster/record_summary.dart';
import 'package:outer_office/settings/oo_config.dart';
import 'package:outer_office/theme/oo_theme.dart';

import 'looks.dart';
import 'record_editor_harness.dart' show openMore;
import 'setting_findings.dart';
import 'shell_navigation.dart';
import 'routes_test.dart' show browserBackTo;
import 'search_level.dart';

import 'package:outer_office/routes/oo_record_home.dart';

/// The routes' answers, as the gateway's types declare them.
final _forms = jsonDecode(
  File('assets/record_forms.json').readAsStringSync(),
) as Map<String, dynamic>;

Map<String, Object?> _schema(String kind) =>
    (_forms[kind] as Map<String, dynamic>)['schema'] as Map<String, Object?>;
Map<String, Object?> _form(String kind) =>
    (_forms[kind] as Map<String, dynamic>)['form'] as Map<String, Object?>;

FormModel _model(String kind, [Map<String, Object?> value = const {}]) =>
    ooFormModel(schema: _schema(kind), form: _form(kind), value: value);

http.Response _json(Object? body, [int status = 200]) => http.Response(
  jsonEncode(body),
  status,
  headers: {'content-type': 'application/json'},
);

/// The roster routes of a gateway, over records held in memory.
class FakeRoster {
  FakeRoster({this.writable = true, Map<String, Map<String, dynamic>>? records})
    : records = records ?? {};

  final bool writable;

  /// `kind/key` to its definition; a Station's own record is `kind@station/key`.
  final Map<String, Map<String, dynamic>> records;
  final requests = <http.Request>[];
  int revision = 12;

  /// Refuses a save with this reason, once, naming `refuseFindings`.
  String? refuse;
  List<Map<String, Object?>> refuseFindings = const [];

  /// Holds a save back with these findings and changes until it is sent with `confirm=true`.
  List<Map<String, Object?>>? hold;
  List<String> holdChanges = const [];

  /// The digest a held answer gives; a save that does not give it back is held as well.
  String? approves;

  /// An Operation's effective view by codename, as `roster/operation/ID/effective` answers it.
  final effective = <String, Map<String, dynamic>>{};

  String _token(String id) => jsonEncode(records[id]).hashCode.toString();

  http.Response answer(http.Request request) {
    requests.add(request);
    final parts = request.url.pathSegments;
    if (parts.length == 6 &&
        parts[3] == 'operation' &&
        parts[5] == 'effective') {
      final view = effective[parts[4]];
      return view == null ? http.Response('', 404) : _json(view);
    }
    final kind = parts[3];
    final station = request.url.queryParameters['station'];
    final scope = station == null ? kind : '$kind@$station';
    if (parts.length == 5 && parts[4] == 'schema') {
      return _json(_forms[kind]);
    }
    if (parts.length == 4) {
      return _json({
        'kind': kind,
        'revision': '$revision',
        'writable': writable,
        'records': [
          for (final id in records.keys)
            if (id.startsWith('$scope/'))
              {
                'key': id.substring(scope.length + 1),
                'definition': records[id],
                'revision': _token(id),
              },
        ],
      });
    }
    final id = '$scope/${parts[4]}';
    final expected = request.headers['if-match']?.replaceAll('"', '');
    final now = records.containsKey(id) ? _token(id) : '0';
    if (expected != null && expected != now) {
      return _json({'changed': now}, 409);
    }
    if (hold case final findings? when request.method == 'PUT') {
      final query = request.url.queryParameters;
      if (query['confirm'] != 'true' || query['approves'] != approves) {
        return _json({
          'applied': false,
          'findings': findings,
          'changes': holdChanges,
          'approves': ?approves,
        });
      }
    }
    if (refuse case final reason?) {
      refuse = null;
      return _json({'refused': reason, 'findings': refuseFindings}, 422);
    }
    if (request.method == 'DELETE') {
      if (records.remove(id) == null) return http.Response('', 404);
    } else {
      records[id] = (jsonDecode(request.body) as Map).cast<String, dynamic>();
    }
    revision += 1;
    return _json({'revision': '$revision'});
  }

  http.Request get lastWrite =>
      requests.lastWhere((request) => request.method != 'GET');
}

/// What the Stations report they have loaded, as `GET /v1/user/providers` merges it.
const _reported = <String, Object?>{
  'hosts': ['station-a', 'station-b'],
  'differs': <String>[],
  'providers': [
    {
      'id': 'claude',
      'name': 'Claude Code',
      'kinds': ['ai6_agent_handler'],
      'hosts': ['station-a', 'station-b'],
      'schema': {
        'type': 'object',
        'properties': {
          'allowed_tools': {
            'type': 'array',
            'items': {'type': 'string'},
            'title': 'Allowed tools',
            'description': 'Tools the Agent may call.',
            'x-section': 'agent',
          },
          'program': {
            'type': 'string',
            'title': 'Program',
            'description': 'The command that starts it.',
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
          'keepalive_secs': {
            'type': 'integer',
            'title': 'Keepalive',
            'description': 'Seconds between probes.',
          },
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
          'image': {
            'type': 'string',
            'title': 'Disk image',
            'description': 'The image the machine boots.',
          },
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
          'root': {
            'type': 'string',
            'title': 'Root directory',
            'description': 'Where the secret files are.',
          },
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
          'repo': {
            'type': 'string',
            'title': 'Repository',
            'description': 'owner/name.',
          },
        },
      },
    },
    {
      'id': 'git',
      'name': 'git',
      'kinds': ['ai6_safehouse'],
      'hosts': ['station-a'],
    },
    {
      'id': 'copy',
      'name': 'copy',
      'kinds': ['ai6_safehouse'],
      'hosts': ['station-a'],
    },
  ],
};

const _allFamilies = <String, List<String>>{
  'charges': ['config.read', 'config.manage'],
  'theaters': ['config.read', 'config.manage'],
  'loadouts': ['config.read', 'config.manage'],
  'sandboxes': ['config.read', 'config.manage'],
  'mcps': ['config.read', 'config.manage'],
  'overlays': ['config.read', 'config.manage'],
  'secrets': ['config.read', 'config.manage'],
  'secret_providers': ['config.read', 'config.manage'],
  'pools': ['config.read', 'config.manage'],
  'plugins': ['config.read', 'config.manage'],
  'tls': ['config.read', 'config.manage'],
  'cables': ['config.read', 'config.manage'],
  'station': ['config.read', 'config.manage'],
  'unex': ['config.read', 'config.manage'],
  'registry': ['config.read', 'config.manage'],
  'cache': ['config.read', 'config.manage'],
};

MissionBoard _signedIn(
  FakeRoster roster, {
  List<String> actions = const ['roster.read', 'roster.manage'],
  Map<String, List<String>> config = _allFamilies,
  Map<String, Object?> providers = _reported,
  List<Map<String, Object?>> models = const [],
}) {
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    pollInterval: null,
    client: MockClient((request) async {
      if (request.url.path.startsWith('/v1/user/roster/')) {
        return roster.answer(request);
      }
      if (request.url.path == '/v1/user/providers') return _json(providers);
      if (request.url.path == '/v1/user/models') return _json(models);
      if (request.url.path.endsWith('/agents')) return _json(const []);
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
    operations: const [
      UserOperationAccess(
        operationId: 'alpha',
        actions: ['mission.read', 'agent.read'],
      ),
    ],
    roster: actions,
    config: config,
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
      {
        'station_id': 'station-b',
        'healthy': true,
        'headquarters': false,
        'seen': 1000,
        'roles': ['execution'],
        'running': 0,
        'capacity': 4,
        'operations': <String>[],
        'config': {
          'revision': '12',
          'needs_restart': ['theaters.toml'],
        },
      },
    ],
  });
  return board;
}

Future<void> _open(
  WidgetTester tester,
  MissionBoard board,
  Object page, {
  Size size = const Size(1000, 1600),
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  addTearDown(board.dispose);
  if (page case final OoRecordHome home) {
    tester.binding.platformDispatcher.defaultRouteNameTestValue = home
        .route()
        .location;
    addTearDown(
      tester.binding.platformDispatcher.clearDefaultRouteNameTestValue,
    );
  }
  await tester.pumpWidget(OuterOfficeApp(board: board, desktopWindows: false));
  if (page is String) await openPage(tester, page);
  await tester.pumpAndSettle();
}

Finder _field(String path) => find.byKey(Key('form-field-$path'));

/// The text box at [path], whatever wraps it.
Finder _box(String path) => find.descendant(
  of: _field(path),
  matching: find.byType(EditableText),
  matchRoot: true,
);

/// The menu of a closed choice at [path].
Finder _menu(String path) => _field(path);

/// Opens the more settings of a section: an Agent's harness holds its routes and handler settings.
Future<void> _showMore(WidgetTester tester, [String section = 'harness']) =>
    openMore(tester, section, required: true);

Future<void> _type(WidgetTester tester, String path, String text) async {
  await tester.ensureVisible(_field(path));
  await tester.pumpAndSettle();
  await tester.enterText(_box(path), text);
  await tester.pumpAndSettle();
}

Future<void> _press(WidgetTester tester, String key) async {
  final button = find.byKey(Key(key));
  await tester.ensureVisible(button);
  await tester.pumpAndSettle();
  await tester.tap(button);
  await tester.pumpAndSettle();
}

/// The service of the open model dialog, offered or typed.
final _service = find.byWidgetPredicate(
  (widget) => widget.key.toString().contains('entry-service-'),
);

Future<void> _typeIn(WidgetTester tester, Finder field, String text) async {
  await tester.enterText(
    find.descendant(of: field, matching: find.byType(EditableText)),
    text,
  );
  await tester.pumpAndSettle();
}

/// Closes "More settings" of a model, then the model's dialog.
Future<void> _closeModel(WidgetTester tester) async {
  await tester.tap(find.text('Done').last);
  await tester.pumpAndSettle();
  await _press(tester, 'entry-done');
}

/// How a stored Theater is reached: a record without it is not one the gateway keeps.
const _reached = <String, Object?>{
  'access': {
    'ssh': {'host': 'lab.example'},
  },
};

const _kinds = {
  'operations': ('Operations', 'path', '/srv/alpha'),
  'agents': ('Agents', 'description', 'A case officer'),
  'roles': ('Agent roles', 'purpose', 'Runs cases'),
  'covers': ('Cover policies', 'description', 'Named'),
  'assistant': ("Moneypenny's settings", 'personal_repo', '/srv/{person}.git'),
  'charges': ('Charges', 'agent', 'M-00'),
  'theaters': ('Theaters', 'workdir', '/work'),
  'sandboxes': ('Sandbox profiles', 'backend', 'bubblewrap'),
  'overlays': ('Overlays', 'path', '/overlays/house'),
  'secrets': ('Secrets', 'env', 'TOKEN'),
};

void main() {
  group('the model', () {
    test('every kind of record fits its form and lays out', () {
      for (final kind in [..._kinds.keys, 'roster', 'registry']) {
        final model = _model(kind);
        expect(model.layout(), isNotEmpty, reason: kind);
        model.dispose();
      }
    });

    test('a record reads back as it was, each value its own kind', () {
      const operation = <String, Object?>{
        'path': '/srv/alpha',
        'inherit': false,
        'roster': ['007', '006'],
        'clearance': '00',
        'station_labels': {'os': 'linux', 'a.b': 'dotted'},
        'pools': <String>[],
        'limit_fallback_secs': 60,
        'workspace': {
          'settings': {'branch': '{id}', 'isolate': false},
        },
        'budget': {'run_tokens': 10, 'mission_cost_usd': 1.5},
        'cover_identity': {'name': 'Field', 'email': 'f@example.invalid'},
        'green_ink': {
          'unattended': {
            '00': ['push'],
          },
        },
        'vetting': {'max_per_hour': 5, 'screening': 'all'},
        'sources': {
          'tracker': {'kind': 'github', 'every': 60},
        },
        'sleepers': {
          'round': {
            'schedule': '0 6 * * 1',
            'title': 'Weekly',
            'priority': 2,
            'each_station': true,
          },
        },
      };
      final model = _model('operations', operation);
      addTearDown(model.dispose);
      expect(model.value(), operation);

      final words = _model('operations', {'vetting': 'off'});
      addTearDown(words.dispose);
      expect(words.value(), {'vetting': 'off'});

      const agent = <String, Object?>{
        'handler_settings': {
          'command': 'agent',
          'args': ['--acp'],
          'request_timeout_ms': 5,
          'quiet': true,
        },
        'limits': {'stall_timeout': 45.5},
        'env': {'LANG': 'C'},
        'priority': 5,
      };
      final agents = _model('agents', agent);
      addTearDown(agents.dispose);
      expect(agents.value(), agent);

      const assistant = <String, Object?>{
        'limits': {'message_bytes': 'none', 'events': 3},
        'desk': {'idle': 'none', 'job_wait': 0.5},
        'views': {'blocks': 1},
        'shared': {
          'ops': {'repo': '/srv/ops.git', 'write': true},
        },
      };
      final settings = _model('assistant', assistant);
      addTearDown(settings.dispose);
      expect(settings.value(), assistant);
    });

    test(
      'a Sleeper that sweeps a Source keeps it when the record is saved',
      () {
        const operation = <String, Object?>{
          'sleepers': {
            'round': {
              'schedule': '0 6 * * 1',
              'title': 'Weekly',
              'sweep': 'tracker',
            },
          },
        };
        final model = _model('operations', operation);
        addTearDown(model.dispose);
        expect(model.value(), operation);
        expect(model.text('sleepers["round"].sweep'), 'tracker');
      },
    );

    test('an entry of a map of groups lays out by its own form', () {
      final model = _model('operations', {
        'sleepers': {
          'round': {'schedule': '0 6 * * 1', 'title': 'Weekly'},
        },
      });
      addTearDown(model.dispose);
      expect(model.mapKeys('sleepers'), ['round']);
      const entry = 'sleepers["round"]';
      expect(model.layout(entry).single.fields, contains('schedule'));
      expect(model.hints(entry, 'schedule').placeholder, '0 6 * * 1');
      expect(model.hints(entry, 'prompt').widget, 'textarea');
      expect(model.isVisible(entry, 'prompt'), isTrue);
      expect(model.text('$entry.title'), 'Weekly');
    });

    test(
      'a list emptied on purpose stays empty, and one left alone stays absent',
      () {
        final model = _model('operations', {
          'exposure': {
            'restrict': ['cables'],
          },
        });
        addTearDown(model.dispose);
        model.removeFromList('exposure.restrict', 0);
        expect(model.value(), {
          'exposure': {'restrict': <Object?>[]},
        });
      },
    );

    test(
      'a null that is a key not given stays null, shown with the default',
      () {
        // The second is an optional bound: the null is the option's, not the bound's.
        for (final (kind, value) in [
          (
            'assistant',
            {
              'limits': {'turn_cost_micro_usd': null},
            },
          ),
          ('station', {'partial_line_bytes': null}),
        ]) {
          final model = _model(kind, value);
          addTearDown(model.dispose);
          expect(
            model.value(),
            value,
            reason: 'nothing is written that was not touched',
          );
        }
      },
    );

    test('a null the record reads as no bound is the word it reads as', () {
      Map<String, Object?> bound(Map<String, Object?> extra) => {
        'type': 'object',
        'properties': {
          'live': {
            'anyOf': [
              {'type': 'integer', 'minimum': 0},
              {
                'type': 'string',
                'enum': ['none'],
              },
            ],
            'default': 4,
            ...extra,
          },
        },
      };
      final reads = ooFormModel(
        schema: bound({'x-null-reads-as': 'none'}),
        value: const {'live': null},
      );
      addTearDown(reads.dispose);
      expect(reads.value(), {'live': 'none'});
      final other = ooFormModel(schema: bound({}), value: const {'live': null});
      addTearDown(other.dispose);
      expect(other.value(), {'live': null});
    });

    test('a null is No limit only where the record reads it so', () {
      Map<String, Object?> bound(String? reads) => {
        'anyOf': [
          {'type': 'integer', 'minimum': 0},
          {
            'type': 'string',
            'enum': ['none'],
            'x-enum-labels': {'none': 'No limit'},
          },
        ],
        'title': 'A bound',
        'default': 5,
        'x-null-reads-as': ?reads,
      };
      final schema = {
        'type': 'object',
        'properties': {
          'lifted': bound('none'),
          'given': bound('default'),
          'unsaid': bound(null),
        },
      };
      final model = ooFormModel(
        schema: schema,
        value: const {'lifted': null, 'given': null, 'unsaid': null},
      );
      addTearDown(model.dispose);
      // What was a null is still one on a save, and shows as not set with its default.
      expect(model.value(), {'lifted': 'none', 'given': null, 'unsaid': null});
      expect(model.modified.map((field) => field.path), ['lifted']);
    });

    test('what will not read as its kind is named, by its path', () {
      final model = _model('agents');
      addTearDown(model.dispose);
      model.setText('priority', 'soon');
      model.setText('budget.run_tokens', '1.5');
      final issues = <String, String>{};
      model.value(issues: issues);
      expect(issues.keys, unorderedEquals(['priority', 'budget.run_tokens']));
    });

    test('a field shows by what the form says, and hiding reads values', () {
      final model = _model('operations');
      addTearDown(model.dispose);
      expect(model.isVisible('harness', 'pin'), isFalse);
      model.setText('harness.project_settings', 'pinned');
      expect(model.isVisible('harness', 'pin'), isTrue);
    });

    test('a refusal is matched to the longest field it names', () {
      final model = _model('operations');
      addTearDown(model.dispose);
      expect(
        model.fieldNamedIn('Operation "x": workspace.source must be'),
        'workspace.source',
      );
      expect(
        model.fieldNamedIn('roster revision 3: clearance is not one of'),
        'clearance',
      );
      expect(model.fieldNamedIn('the database is on fire'), isNull);
    });

    test('summaries use titles and labels, never the file format', () {
      expect(
        summaryOf(_schema('agents'), {
          'handler': 'claude',
          'clearance': '00',
          'roles': ['case-officer', 'desk'],
          'limits': {'history': 3},
        }),
        [
          'Handler: claude',
          'Roles: case-officer, desk',
          'Clearance: 00: acts unattended where the Operation allows',
        ],
      );
    });

    test('the renderer knows no kind of record', () {
      for (final name in ['form_model.dart', 'form_dialog.dart']) {
        final source = File('lib/forms/$name').readAsStringSync();
        expect(
          RegExp(
            'Agent|Operation|Moneypenny|Mission|Station|roster',
            caseSensitive: false,
          ).hasMatch(source),
          isFalse,
          reason: name,
        );
      }
    });
  });

  group('the form', () {
    for (final id in OoSide.values) {
      testWidgets('it is drawn in the app\'s own theme: ${id.name}', (
        tester,
      ) async {
        final model = FormModel(
          schema: const {
            'type': 'object',
            'properties': {
              'name': {'type': 'string', 'title': 'Name'},
              'tags': {
                'type': 'array',
                'title': 'Tags',
                'items': {'type': 'string'},
              },
            },
          },
          form: const {},
          value: const {'name': 'M'},
        );
        addTearDown(model.dispose);
        final theme = ooTheme(id);
        await tester.pumpWidget(
          MaterialApp(
            theme: theme,
            home: Scaffold(
              body: SingleChildScrollView(child: CaneyForm(model: model)),
            ),
          ),
        );
        await tester.pumpAndSettle();
        final typed = tester.widget<EditableText>(
          find.descendant(
            of: _field('name'),
            matching: find.byType(EditableText),
          ),
        );
        expect(typed.style.color, theme.colorScheme.onSurface);
        final inside = Theme.of(tester.element(_field('name')));
        expect(inside.colorScheme, theme.colorScheme);
        expect(
          inside.textButtonTheme,
          theme.textButtonTheme,
          reason: 'its buttons have the app\'s shape, not only its colours',
        );
        expect(inside.extension<OoTokens>(), theme.extension<OoTokens>());
      });
    }

    testWidgets('a secret is masked and never put back in its box', (
      tester,
    ) async {
      final model = FormModel(
        schema: const {
          'type': 'object',
          'properties': {
            'token': {
              'type': 'string',
              'title': 'Token',
              'writeOnly': true,
              'x-sensitive': true,
            },
          },
        },
        form: const {},
        value: const {'token': 'hunter2'},
      );
      addTearDown(model.dispose);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(child: CaneyForm(model: model)),
          ),
        ),
      );
      await tester.pumpAndSettle();
      final box = tester.widget<TextField>(_field('token'));
      expect(box.obscureText, isTrue);
      expect(box.controller!.text, isEmpty);
      expect(find.text('hunter2'), findsNothing);
      expect(find.text('Set; type to replace it'), findsOneWidget);
      expect(model.value(), {'token': 'hunter2'}, reason: 'kept, not lost');
      await tester.enterText(_field('token'), 'new');
      expect(model.value(), {'token': 'new'});
      await tester.enterText(_field('token'), '');
      expect(model.value(), {'token': 'hunter2'});
    });

    testWidgets(
      'a strategy is chosen as one or as several in order, and one is '
      'written as its name',
      (tester) async {
        const names = {
          'type': 'string',
          'enum': ['headroom', 'round_robin', 'priority'],
          'x-enum-labels': {
            'headroom': 'Headroom: the most quota left',
            'round_robin': 'Round robin',
            'priority': 'Priority',
          },
        };
        const schema = <String, Object?>{
          'type': 'object',
          'properties': {
            'strategy': {
              'anyOf': [
                {
                  'anyOf': [
                    names,
                    {'type': 'array', 'items': names},
                  ],
                },
                {'type': 'null'},
              ],
              'title': 'Strategy',
              'default': 'headroom',
            },
          },
        };
        final model = ooFormModel(
          schema: schema,
          value: const {'strategy': 'priority'},
        );
        addTearDown(model.dispose);
        expect(model.value(), {'strategy': 'priority'}, reason: 'as stored');
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SingleChildScrollView(child: CaneyForm(model: model)),
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(find.byKey(const Key('form-entry-strategy-0')), findsOneWidget);
        await tester.tap(find.text('Headroom: the most quota left'));
        await tester.pump();
        expect(model.value(), {
          'strategy': ['priority', 'headroom'],
        });
        expect(model.modified.single.path, 'strategy');

        final unset = ooFormModel(schema: schema);
        addTearDown(unset.dispose);
        expect(unset.modified, isEmpty);
        expect(unset.value(), isEmpty);
        final fallback = ooFormModel(
          schema: schema,
          value: const {'strategy': 'headroom'},
        );
        addTearDown(fallback.dispose);
        expect(fallback.modified, isEmpty, reason: 'the default, written out');
      },
    );

    testWidgets('the Agent balance and the pool strategy are written as one '
        'name or a list, and no list of the roster is masked or read-only', (
      tester,
    ) async {
      for (final (kind, key) in [
        ('agents', 'balance'),
        ('pools', 'strategy'),
      ]) {
        final one = _model(kind, {key: 'priority'});
        addTearDown(one.dispose);
        expect(one.value()[key], 'priority', reason: '$kind: as stored');
        final many = _model(kind, {
          key: ['priority', 'headroom'],
        });
        addTearDown(many.dispose);
        expect(many.value()[key], ['priority', 'headroom']);
        final unset = _model(kind);
        addTearDown(unset.dispose);
        expect(unset.value().containsKey(key), isFalse, reason: 'not written');
      }
      // Every list the roster's records hold that is not a secret is drawn as plain, editable
      // entries.
      await tester.binding.setSurfaceSize(const Size(800, 3000));
      addTearDown(() => tester.binding.setSurfaceSize(null));
      final model = _model('agents', {
        'balance': ['priority', 'headroom'],
      });
      addTearDown(model.dispose);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(child: CaneyForm(model: model)),
          ),
        ),
      );
      await tester.pumpAndSettle();
      // What holds a value is shown without opening "More settings".
      expect(find.byKey(const Key('form-entry-balance-0')), findsOneWidget);
      expect(find.byKey(const Key('form-entry-balance-1')), findsOneWidget);
      for (final each in tester.widgetList<EditableText>(
        find.byType(EditableText),
      )) {
        expect(each.obscureText, isFalse);
        expect(each.readOnly, isFalse);
      }
    });

    testWidgets('a number shows its unit and what it comes to, a bound can be '
        'lifted, and a choice offers its labels', (tester) async {
      final model = _model('assistant');
      addTearDown(model.dispose);
      await tester.binding.setSurfaceSize(const Size(800, 1600));
      addTearDown(() => tester.binding.setSurfaceSize(null));
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(child: CaneyForm(model: model)),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(
        find.textContaining('None: no web tools, and scripts reach no host'),
        findsOneWidget,
      );
      await tester.tap(find.text('Limits'));
      await tester.pumpAndSettle();
      await tester.ensureVisible(find.text('Her desk on each Station'));
      await tester.tap(find.text('Her desk on each Station'));
      await tester.pumpAndSettle();
      await tester.enterText(_box('desk.idle'), '3600');
      await tester.pumpAndSettle();
      expect(find.text('seconds'), findsWidgets);
      await tester.ensureVisible(find.byKey(const Key('form-word-desk.live')));
      await tester.tap(find.byKey(const Key('form-word-desk.live')));
      await tester.pumpAndSettle();
      expect(model.value(), {
        'desk': {'idle': 3600, 'live': 'none'},
      });
    });

    testWidgets('the roster settings say how often limited accounts are read '
        'again', (tester) async {
      final model = _model('roster');
      addTearDown(model.dispose);
      await tester.binding.setSurfaceSize(const Size(800, 1600));
      addTearDown(() => tester.binding.setSurfaceSize(null));
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(child: CaneyForm(model: model)),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(
        find.text('Keep a reading of an account\'s usage for'),
        findsOneWidget,
      );
      await tester.ensureVisible(_field('usage.keep'));
      await tester.enterText(_box('usage.keep'), '120');
      await tester.pumpAndSettle();
      expect(model.value(), {
        'usage': {'keep': 120},
      });
    });

    testWidgets('a field waits on another: choosing it shows and hides', (
      tester,
    ) async {
      final model = _model('assistant');
      addTearDown(model.dispose);
      await tester.binding.setSurfaceSize(const Size(800, 1600));
      addTearDown(() => tester.binding.setSurfaceSize(null));
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(child: CaneyForm(model: model)),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(_field('allowed_hosts'), findsNothing);
      expect(_field('denied_networks'), findsNothing);
      await tester.tap(_field('network'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Limited: only the hosts listed').last);
      await tester.pumpAndSettle();
      expect(_field('allowed_hosts'), findsOneWidget);
      expect(_field('denied_networks'), findsNothing);
      await tester.tap(_field('network'));
      await tester.pumpAndSettle();
      await tester.tap(
        find.text('Open: all the Station reaches, and web search').last,
      );
      await tester.pumpAndSettle();
      expect(_field('allowed_hosts'), findsNothing);
      expect(_field('denied_networks'), findsOneWidget);
    });
  });

  group('a field that picks a provider', () {
    Future<void> choose(WidgetTester tester, String path, String label) async {
      await tester.ensureVisible(_field(path));
      await tester.tap(_menu(path));
      await tester.pumpAndSettle();
      await tester.tap(find.text(label).last);
      await tester.pumpAndSettle();
    }

    testWidgets('offers the providers the Stations report and draws the '
        'chosen one\'s own settings', (tester) async {
      final roster = FakeRoster();
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.agent);
      await tester.tap(find.text('Add'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byKey(const Key('record-form-key')), '007');

      await _press(tester, 'model-add');
      await tester.tap(_service);
      await tester.pumpAndSettle();
      expect(find.text('Claude Code'), findsWidgets);
      expect(find.text('Codex'), findsWidgets);
      expect(find.text('git'), findsNothing, reason: 'another kind');
      await tester.tap(find.text('Claude Code').last);
      await tester.pumpAndSettle();
      await _press(tester, 'entry-more');

      // Claude's form: only what an Agent may set, not the Station's program.
      final settings = find.byKey(
        const Key('provider-settings-handler_settings'),
      );
      await tester.ensureVisible(settings);
      expect(
        find.descendant(of: settings, matching: find.text('Allowed tools')),
        findsOneWidget,
      );
      expect(
        find.descendant(of: settings, matching: find.text('Program')),
        findsNothing,
      );

      // Another handler draws its own form: codex takes none.
      await choose(tester, 'handler', 'Codex (codex)');
      expect(
        find.descendant(of: settings, matching: find.text('Allowed tools')),
        findsNothing,
      );
      expect(find.text('codex takes no settings.'), findsOneWidget);

      await choose(tester, 'handler', 'Claude Code (claude)');
      await tester.enterText(
        find.descendant(
          of: find.descendant(
            of: settings,
            matching: find.byKey(
              const Key('form-field-handler_settings.allowed_tools'),
            ),
          ),
          matching: find.byType(EditableText),
        ),
        'Read',
      );
      await tester.pumpAndSettle();
      await _closeModel(tester);
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      final saved = roster.records['agents/007']!;
      expect(saved['handler'], 'claude');
      expect(saved['handler_settings'], {
        'allowed_tools': ['Read'],
      });
      expect(saved.keys, isNot(contains('program')));
    });

    testWidgets('a Theater reached by a transport draws that transport\'s '
        'settings, and keeps what the form does not draw', (tester) async {
      final roster = FakeRoster(
        records: {
          'theaters/box': {
            'access': {
              'transport': {
                'provider': 'ssh',
                'config': {'keepalive_secs': 45},
              },
            },
            'runner': {'address': 'keep-me'},
          },
        },
      );
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.theater);
      await tester.tap(find.byTooltip('Edit box'));
      await tester.pumpAndSettle();
      final settings = find.byKey(
        const Key('provider-settings-access.transport.config'),
      );
      await tester.ensureVisible(settings);
      expect(
        find.descendant(of: settings, matching: find.text('Keepalive')),
        findsOneWidget,
      );
      await choose(tester, 'access.transport.provider', 'QEMU (qemu)');
      expect(
        find.descendant(of: settings, matching: find.text('Keepalive')),
        findsNothing,
      );
      expect(
        find.descendant(of: settings, matching: find.text('Disk image')),
        findsOneWidget,
      );
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      final saved = roster.records['theaters/box']!;
      expect((saved['access'] as Map)['transport'], {
        'provider': 'qemu',
      }, reason: 'ssh\'s settings are not qemu\'s');
      expect(saved['runner'], {'address': 'keep-me'});
    });

    testWidgets('a route inside a list draws its own handler\'s settings', (
      tester,
    ) async {
      final roster = FakeRoster(
        records: {
          'agents/007': {
            'route': [
              {
                'handler': 'claude',
                'handler_settings': {
                  'allowed_tools': ['Read'],
                },
              },
              {'handler': 'codex'},
            ],
          },
        },
      );
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.agent);
      await tester.tap(find.byTooltip('Edit 007'));
      await tester.pumpAndSettle();
      await _press(tester, 'model-edit-0');
      await _press(tester, 'entry-more');
      final settings = find.byKey(
        const Key('provider-settings-handler_settings'),
      );
      expect(
        find.descendant(of: settings, matching: find.text('Allowed tools')),
        findsOneWidget,
      );
      await _closeModel(tester);
      await _press(tester, 'model-edit-1');
      await _press(tester, 'entry-more');
      expect(find.text('codex takes no settings.'), findsOneWidget);
      await _closeModel(tester);
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      final saved = roster.records['agents/007']!;
      expect(((saved['route'] as List).first as Map)['handler_settings'], {
        'allowed_tools': ['Read'],
      });
    });

    testWidgets(
      'a trust-root family shows the findings of a change and saves it '
      'when confirmed',
      (tester) async {
        final roster = FakeRoster()
          ..holdChanges = ['stores a credential in the record']
          ..hold = [
            settingFinding(
              section: 'provider:secret/vault',
              key: 'inline_credential',
              value: 'true',
              ruleValue: 'false',
            ),
          ];
        final board = _signedIn(roster);
        await _open(tester, board, OoRecordHome.unex);
        await tester.tap(find.text('Add'));
        await tester.pumpAndSettle();
        await _type(tester, 'directory', 'people');
        await tester.tap(find.text('Save'));
        await tester.pumpAndSettle();
        expect(find.byKey(const Key('record-form-held')), findsOneWidget);
        expect(find.text('Outside policy default'), findsOneWidget);
        expect(
          find.text('provider:secret/vault inline_credential'),
          findsOneWidget,
        );
        expect(
          find.text('• stores a credential in the record'),
          findsOneWidget,
        );
        expect(roster.records.containsKey('unex/settings'), isFalse);
        await tester.ensureVisible(
          find.byKey(const Key('record-form-confirm')),
        );
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('record-form-confirm')));
        await tester.pumpAndSettle();
        expect(roster.records['unex/settings']!['directory'], 'people');
        expect(roster.lastWrite.url.queryParameters['confirm'], 'true');
      },
    );

    testWidgets('a save that also approves what stood there says so first', (
      tester,
    ) async {
      const line = 'agent 007: saving also approves HTTPS_PROXY';
      const later = 'agent 007: saving also approves ALL_PROXY';
      final roster = FakeRoster()
        ..holdChanges = [line]
        ..approves = 'd1'
        ..hold = [];
      final board = _signedIn(
        roster,
        providers: const {'providers': <Object?>[], 'hosts': <String>[]},
      );
      await _open(tester, board, OoRecordHome.agent);
      await tester.tap(find.text('Add'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byKey(const Key('record-form-key')), '007');
      await _press(tester, 'model-add');
      await _typeIn(tester, _service, 'claude');
      await _press(tester, 'entry-done');
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(find.text('• $line'), findsOneWidget);
      expect(find.textContaining('Nothing was saved yet.'), findsOneWidget);
      expect(find.textContaining('outside the policy'), findsNothing);
      expect(roster.records.containsKey('agents/007'), isFalse);
      final approve = find.widgetWithText(FilledButton, 'Save and approve');
      await tester.ensureVisible(approve);
      await tester.pumpAndSettle();
      // The yes is to the text on the screen: something else by then is shown before it is stored.
      roster
        ..holdChanges = [later]
        ..approves = 'd2';
      await tester.tap(approve);
      await tester.pumpAndSettle();
      expect(roster.lastWrite.url.queryParameters['approves'], 'd1');
      expect(roster.records.containsKey('agents/007'), isFalse);
      expect(find.text('• $line'), findsNothing);
      expect(find.text('• $later'), findsOneWidget);
      await tester.ensureVisible(approve);
      await tester.pumpAndSettle();
      await tester.tap(approve);
      await tester.pumpAndSettle();
      expect(roster.records['agents/007'], {'handler': 'claude'});
      expect(roster.lastWrite.url.queryParameters, {
        'confirm': 'true',
        'approves': 'd2',
      });
    });

    testWidgets('lets the ID be typed when no host reports a catalog', (
      tester,
    ) async {
      final roster = FakeRoster();
      final board = _signedIn(
        roster,
        providers: const {'providers': <Object?>[], 'hosts': <String>[]},
      );
      await _open(tester, board, OoRecordHome.agent);
      await tester.tap(find.text('Add'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byKey(const Key('record-form-key')), '007');
      await _press(tester, 'model-add');
      await _typeIn(tester, _service, 'claude');
      await _press(tester, 'entry-done');
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(roster.records['agents/007'], {'handler': 'claude'});
    });

    testWidgets('a secret provider\'s settings sit beside its name', (
      tester,
    ) async {
      final roster = FakeRoster(
        records: {
          'secret_providers/vault': {
            'provider': 'file',
            'root': '/run/secrets',
            'other': 'kept',
          },
        },
      );
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.secretProvider);
      await tester.tap(find.byTooltip('Edit vault'));
      await tester.pumpAndSettle();
      // The provider's settings stand beside its name, among the record's own fields.
      await tester.ensureVisible(find.text('Root directory'));
      expect(find.text('Root directory'), findsOneWidget);
      await tester.enterText(
        find.descendant(
          of: find.byKey(const Key('form-field-root')),
          matching: find.byType(EditableText),
        ),
        '/run/other',
      );
      await tester.pumpAndSettle();
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(roster.records['secret_providers/vault'], {
        'provider': 'file',
        'root': '/run/other',
        'other': 'kept',
      });
    });
  });

  group('in the configuration sections', () {
    for (final MapEntry(key: kind, value: (label, path, text))
        in _kinds.entries) {
      testWidgets('$label: add, edit and remove', (tester) async {
        final roster = FakeRoster();
        final board = _signedIn(roster);
        await _open(
          tester,
          board,
          OoRecordHome.values.firstWhere((home) => home.kind == kind),
        );

        await tester.tap(find.text('Add'));
        await tester.pumpAndSettle();
        final fixed = kind == 'assistant';
        expect(
          find.byKey(const Key('record-form-key')),
          fixed ? findsNothing : findsOneWidget,
        );
        if (!fixed) {
          await tester.enterText(
            find.byKey(const Key('record-form-key')),
            'new-one',
          );
        }
        await _type(tester, path, text);
        if (kind == 'roles') await _type(tester, 'policy', 'Follow the brief');
        // A Theater is refused without a way to reach it.
        if (kind == 'theaters') {
          await _type(tester, 'access.station', 'station-a');
        }
        await tester.tap(find.text('Save'));
        await tester.pumpAndSettle();
        final key = fixed ? 'settings' : 'new-one';
        final put = roster.lastWrite;
        expect(put.url.path, '/v1/user/roster/$kind/$key');
        expect(put.headers['if-match'], '"0"', reason: 'it must be new');
        expect(roster.records['$kind/$key']![path], text);
        expect(find.textContaining('roster revision 13'), findsOneWidget);
        expect(find.text(key), findsOneWidget);
        expect(find.textContaining('{"'), findsNothing, reason: 'never JSON');

        await tester.tap(find.byTooltip('Edit $key'));
        await tester.pumpAndSettle();
        expect(find.byKey(const Key('record-form-key')), findsNothing);
        await _type(tester, path, '$text 2');
        await tester.tap(find.text('Save'));
        await tester.pumpAndSettle();
        expect(roster.records['$kind/$key']![path], '$text 2');
        expect(roster.lastWrite.headers['if-match'], isNot('"0"'));

        await tester.tap(find.byTooltip('Remove $key'));
        await tester.pumpAndSettle();
        expect(find.text('Remove $key?'), findsOneWidget);
        await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
        await tester.pumpAndSettle();
        expect(roster.records.containsKey('$kind/$key'), isFalse);
        expect(find.text('No records of this kind.'), findsOneWidget);
      });
    }

    testWidgets('a person without config.read is not offered Charges, and one '
        'with it alone edits none', (tester) async {
      final roster = FakeRoster(
        records: {
          'charges/operation:G': {'agent': 'M-00'},
        },
      );
      final board = _signedIn(roster, config: const {});
      await _open(tester, board, OoRecordHome.charge);
      expect(
        find.text('This account may not read this section.'),
        findsOneWidget,
      );
      expect(find.text('Charge defaults'), findsNothing);
      expect(
        roster.requests.where(
          (request) => request.url.path.endsWith('/charges'),
        ),
        isEmpty,
      );

      final reader = _signedIn(
        roster,
        config: const {
          'charges': ['config.read'],
        },
      );
      await _open(tester, reader, OoRecordHome.charge);
      expect(find.text('operation:G'), findsOneWidget);
      expect(find.text('Add'), findsNothing);
      expect(find.byTooltip('Edit operation:G'), findsNothing);
    });

    testWidgets('a refusal shows on the field it names', (tester) async {
      final roster = FakeRoster(
        records: {
          'agents/007': {'handler': 'claude'},
        },
      );
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.agent);
      await tester.tap(find.byTooltip('Edit 007'));
      await tester.pumpAndSettle();
      roster.refuse = 'Agent "007": clearance is not one of desk, field, 00';
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(
        find.descendant(
          of: _field('clearance'),
          matching: find.text(
            'Agent "007": clearance is not one of desk, field, 00',
          ),
        ),
        findsOneWidget,
      );
      expect(find.text('Save'), findsOneWidget, reason: 'it stays open');
    });

    testWidgets('a write a rule refuses shows the refusal and cannot be '
        'confirmed', (tester) async {
      final roster = FakeRoster();
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.agent);
      await tester.tap(find.text('Add'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byKey(const Key('record-form-key')), 'x');
      const sentence =
          'policy lab (system layer) refuses station peers.pin = true: expects equal false';
      roster
        ..refuse = sentence
        ..refuseFindings = [
          settingFinding(
            policy: 'lab',
            layer: 'system',
            key: 'peers.pin',
            value: 'true',
            ruleValue: 'false',
            response: 'refuse',
          ),
        ];
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(find.text(sentence), findsOneWidget);
      expect(find.text('Outside policy lab'), findsOneWidget);
      expect(find.widgetWithText(Chip, 'refuse'), findsOneWidget);
      expect(find.byKey(const Key('record-form-confirm')), findsNothing);
      expect(find.byKey(const Key('record-form-held')), findsNothing);
    });

    testWidgets('a refusal naming no field shows above the form', (
      tester,
    ) async {
      final roster = FakeRoster();
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.agent);
      await tester.tap(find.text('Add'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byKey(const Key('record-form-key')), 'x');
      roster.refuse = 'the roster it would leave has no room';
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(
        find.text('the roster it would leave has no room'),
        findsOneWidget,
      );
    });

    testWidgets('a save over a newer record offers to reload', (tester) async {
      final roster = FakeRoster(
        records: {
          'agents/007': {'description': 'mine'},
        },
      );
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.agent);
      await tester.tap(find.byTooltip('Edit 007'));
      await tester.pumpAndSettle();
      await _type(tester, 'description', 'yours');
      roster.records['agents/007'] = {'description': 'theirs'};
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(
        find.textContaining('Someone changed this record'),
        findsOneWidget,
      );
      expect(roster.records['agents/007'], {'description': 'theirs'});

      await tester.ensureVisible(find.text('Reload'));
      await tester.tap(find.text('Reload'));
      await tester.pumpAndSettle();
      expect(find.text('theirs'), findsOneWidget);
      await _type(tester, 'description', 'on top of theirs');
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(roster.records['agents/007'], {'description': 'on top of theirs'});
    });

    testWidgets('a removal names what depends on the record', (tester) async {
      final roster = FakeRoster(
        records: {
          'roles/case-officer': {'purpose': 'p', 'policy': 'q'},
          'agents/007': {
            'roles': ['case-officer'],
          },
          'agents/other': {
            'roles': ['else'],
          },
        },
      );
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.role);
      await tester.tap(find.byTooltip('Remove case-officer'));
      await tester.pumpAndSettle();
      expect(find.text('• Agent 007: Roles'), findsOneWidget);
      expect(find.textContaining('Agent other'), findsNothing);
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(roster.records.containsKey('roles/case-officer'), isTrue);
    });

    testWidgets('fields that name something offer it', (tester) async {
      final roster = FakeRoster(
        records: {
          'roles/case-officer': {'purpose': 'p', 'policy': 'q'},
          'agents/007': {'model': 'opus'},
        },
      );
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.agent);
      await tester.tap(find.text('Add'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byKey(const Key('record-form-key')), 'new');
      await tester.ensureVisible(_field('roles'));
      await tester.tap(
        find.descendant(
          of: _field('roles'),
          matching: find.text('case-officer'),
        ),
      );
      await tester.pumpAndSettle();
      await _press(tester, 'model-add');
      await tester.tap(_service);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Codex').last);
      await tester.pumpAndSettle();
      await _typeIn(
        tester,
        find.byKey(const Key('entry-model')),
        'a-model-nobody-listed',
      );
      await _press(tester, 'entry-done');
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(roster.records['agents/new'], {
        'handler': 'codex',
        'model': 'a-model-nobody-listed',
        'roles': ['case-officer'],
      });
    });

    testWidgets(
      'the Agent form shows start options for each model and keeps unknown model entry open',
      (tester) async {
        final roster = FakeRoster(
          records: {
            'agents/007': {
              'route': [
                {'handler': 'claude'},
                {'handler': 'codex'},
              ],
            },
          },
        );
        final discovered = [
          {
            'station': 'station-a',
            'source': 'team/alpha',
            'handler': 'claude',
            'at': 2.0,
            'options': {
              'models': {
                'state': 'known',
                'value': [
                  {
                    'id': 'opus',
                    'name': 'Opus',
                    'efforts': ['low', 'high'],
                  },
                  {'id': 'haiku'},
                ],
              },
              'efforts': {
                'state': 'known',
                'value': [
                  {'id': 'low'},
                  {'id': 'high'},
                ],
              },
              'modes': {
                'state': 'known',
                'value': [
                  {'id': 'manual'},
                ],
              },
              'config': {'state': 'not_supported'},
              'sessions': {'state': 'not_supported'},
            },
          },
          {
            'station': 'station-a',
            'source': '007/codex/-',
            'handler': 'codex',
            'at': 1.0,
            'options': {
              'models': {
                'state': 'unknown',
                'reason': 'codex did not answer in time',
              },
              'efforts': {'state': 'not_supported'},
              'modes': {'state': 'not_supported'},
              'config': {'state': 'not_supported'},
              'sessions': {
                'state': 'known',
                'value': {
                  'sessions': [
                    {'id': 't-1', 'title': 'Fix the leak'},
                  ],
                  'incomplete': 'the page limit was reached',
                },
              },
            },
          },
        ];
        final board = _signedIn(roster, models: discovered);
        await _open(tester, board, OoRecordHome.agent);
        await tester.tap(find.byTooltip('Edit 007'));
        await tester.pumpAndSettle();
        // The first model shows known models and efforts, and not_supported options.
        await _press(tester, 'model-edit-0');
        await _press(tester, 'entry-more');
        final mainOptions = find.byKey(
          const Key('start-options-handler_settings'),
        );
        await tester.ensureVisible(mainOptions);
        await tester.pumpAndSettle();
        expect(mainOptions, findsOneWidget);
        expect(
          find.descendant(
            of: mainOptions,
            matching: find.text('Models: opus (low, high), haiku'),
          ),
          findsOneWidget,
        );
        expect(
          find.descendant(
            of: mainOptions,
            matching: find.text(
              'Options: Not supported: this handler cannot be asked',
            ),
          ),
          findsOneWidget,
        );

        await _closeModel(tester);

        // The second shows why its models are unknown, and a cut session list.
        await _press(tester, 'model-edit-1');
        await _press(tester, 'entry-more');
        final routeOptions = find.byKey(
          const Key('start-options-handler_settings'),
        );
        await tester.ensureVisible(routeOptions);
        await tester.pumpAndSettle();
        expect(routeOptions, findsOneWidget);
        expect(
          find.descendant(
            of: routeOptions,
            matching: find.text(
              'Models: Unknown: codex did not answer in time',
            ),
          ),
          findsOneWidget,
        );
        expect(
          find.descendant(
            of: routeOptions,
            matching: find.text(
              'Sessions: Fix the leak (incomplete: the page limit was reached)',
            ),
          ),
          findsOneWidget,
        );

        // A model can be typed beside an Unknown list.
        await tester.tap(find.text('Done').last);
        await tester.pumpAndSettle();
        await _typeIn(
          tester,
          find.byKey(const Key('entry-model')),
          'custom-model',
        );
        await _press(tester, 'entry-done');
        await tester.tap(find.text('Save'));
        await tester.pumpAndSettle();
        expect(roster.records['agents/007'], {
          'route': [
            {'handler': 'claude'},
            {'handler': 'codex', 'model': 'custom-model'},
          ],
        });
      },
    );

    testWidgets('the configuration can be read, and rows show titled fields', (
      tester,
    ) async {
      final roster = FakeRoster(
        records: {
          'agents/007': {'handler': 'claude', 'priority': 5},
        },
      );
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.agent);
      expect(find.text('Handler: claude · Priority: 5'), findsOneWidget);
      await tester.tap(find.byTooltip('As configuration: 007'));
      await tester.pumpAndSettle();
      expect(find.textContaining('[agent.007]'), findsOneWidget);
      expect(find.textContaining('handler = '), findsOneWidget);
    });

    testWidgets(
      'a record shows as cfg, TOML, JSON and YAML, and each reads back',
      (tester) async {
        final record = {
          'handler': 'claude',
          'priority': 5,
          'env': {'LANG': 'C', 'YES': 'yes'},
          'route': [
            {'handler': 'codex', 'model': 'm'},
          ],
        };
        final roster = FakeRoster(records: {'agents/007': record});
        final board = _signedIn(roster);
        await _open(tester, board, OoRecordHome.agent);
        await tester.tap(find.byTooltip('As configuration: 007'));
        await tester.pumpAndSettle();
        String shown() => tester
            .widget<SelectableText>(find.byKey(const Key('record-text')))
            .data!;
        final document = {
          'agent': {'007': record},
        };
        // `cfg` is what a .cfg file holds: TOML, as `ai6ctl get -o cfg` writes it.
        expect(shown(), contains('[agent.007]'));
        expect(readConfig(shown(), path: 'agents.cfg'), document);
        final texts = <String, String>{'cfg': shown()};
        for (final (label, path, marker) in [
          ('TOML', 'agents.toml', '[agent.007]'),
          ('JSON', 'agents.json', '"agent": {'),
          ('YAML', 'agents.yaml', 'agent:'),
        ]) {
          await tester.tap(find.text(label));
          await tester.pumpAndSettle();
          expect(shown(), contains(marker), reason: label);
          // What a format shows, the shared reader reads back as the same record.
          expect(readConfig(shown(), path: path), document, reason: label);
          texts[label] = shown();
        }
        expect(texts['cfg'], texts['TOML']);
        expect(texts.values.toSet(), hasLength(3));
        // A word YAML reads as a boolean stays text, as a key and as a value.
        expect(texts['YAML'], contains('"YES": "yes"'));
      },
    );

    testWidgets('it fits a phone', (tester) async {
      final roster = FakeRoster(
        records: {
          'agents/007': {
            'handler': 'claude',
            'env': {'LANG': 'C'},
          },
        },
      );
      final board = _signedIn(roster);
      await _open(
        tester,
        board,
        OoRecordHome.agent,
        size: const Size(390, 800),
      );
      // A phone's row unfolds to its buttons.
      await tester.tap(find.byTooltip('More about 007'));
      await tester.pumpAndSettle();
      await tester.tap(find.byTooltip('Edit 007'));
      await tester.pumpAndSettle();
      expect(find.byType(ShellDialog), findsOneWidget);
      // The sections stand on one line, and a press on one still folds it.
      final strip = find.byType(ChoiceStrip<String>);
      expect(tester.getSize(strip).height, lessThanOrEqualTo(60));
      expect(find.byKey(const Key('form-modified-only')), findsOneWidget);
      final about = find.descendant(of: strip, matching: find.text('About'));
      expect(find.byTooltip('Show this section'), findsNothing);
      await tester.tap(about);
      await tester.pumpAndSettle();
      expect(find.byTooltip('Show this section'), findsWidgets);
      await tester.tap(about);
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      for (final title in ['About', 'Limits and spending', 'Retirement']) {
        await tester.scrollUntilVisible(
          find.text(title).last,
          100,
          scrollable: find.byType(Scrollable).last,
        );
        await tester.tap(find.text(title).last);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull, reason: title);
      }
    });
  });

  group('the last families and the record editor', () {
    testWidgets('the Station form saves the Station record', (tester) async {
      final roster = FakeRoster();
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.station);
      await tester.tap(find.text('Add'));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('record-form-key')), findsNothing);
      await _type(tester, 'max_concurrent_missions', '8');
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(roster.records['station/settings'], {
        'max_concurrent_missions': 8,
      });
    });

    testWidgets('the Registry limits form saves the registry record', (
      tester,
    ) async {
      final roster = FakeRoster();
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.registry);
      await tester.tap(find.text('Add'));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('record-form-key')), findsNothing);
      await _type(tester, 'limits.runs.records', '50');
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(roster.records['registry/settings'], {
        'limits': {
          'runs': {'records': 50},
        },
      });
    });

    testWidgets('a provider library is pinned under its file name', (
      tester,
    ) async {
      final roster = FakeRoster();
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.plugin);
      await tester.tap(find.text('Add'));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byKey(const Key('record-form-key')),
        'ai6_claude.dll',
      );
      final pin = 'sha256:${'ab' * 32}';
      await _type(tester, 'pin', pin);
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(roster.records['plugins/ai6_claude.dll'], {'pin': pin});
    });

    testWidgets('a TLS change outside the policy is held, then confirmed', (
      tester,
    ) async {
      final roster = FakeRoster()
        ..hold = [
          settingFinding(
            section: 'tls',
            key: 'allow_resumption',
            value: 'true',
            ruleValue: 'false',
          ),
        ];
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.tls);
      await tester.tap(find.text('Add'));
      await tester.pumpAndSettle();
      await tester.ensureVisible(_field('allow_resumption'));
      await tester.pumpAndSettle();
      await tester.tap(_field('allow_resumption'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('record-form-held')), findsOneWidget);
      expect(find.text('tls allow_resumption'), findsOneWidget);
      expect(find.text('= true'), findsOneWidget);
      expect(roster.records.containsKey('tls/settings'), isFalse);
      await tester.ensureVisible(find.byKey(const Key('record-form-confirm')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('record-form-confirm')));
      await tester.pumpAndSettle();
      expect(roster.records['tls/settings']!['allow_resumption'], true);
      expect(roster.lastWrite.url.queryParameters['confirm'], 'true');
    });

    testWidgets('a Source is drawn with its provider\'s own form', (
      tester,
    ) async {
      final roster = FakeRoster(
        records: {
          'operations/alpha': {
            'sources': {
              'github': {'repo': 'a/b'},
            },
          },
        },
      );
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.operation);
      await tester.tap(find.byTooltip('Edit alpha'));
      await tester.pumpAndSettle();
      await _showMore(tester, 'sources');
      final repository = find.text('Repository');
      await tester.ensureVisible(repository);
      await tester.pumpAndSettle();
      expect(repository, findsOneWidget);
      await _type(tester, 'sources[github].repo', 'c/d');
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(roster.records['operations/alpha'], {
        'sources': {
          'github': {'repo': 'c/d'},
        },
      });
    });

    for (final name in ['a.b', 'my repo', 'say "hi"', '"quoted"', 'x[0]']) {
      testWidgets(
        'a Source named $name keeps its own settings, edited and saved',
        (tester) async {
          final roster = FakeRoster(
            records: {
              'operations/alpha': {
                'sources': {
                  name: {'provider': 'github', 'repo': 'a/b', 'extra': 'e'},
                  'other': {'provider': 'github', 'repo': 'z/z'},
                },
              },
            },
          );
          final board = _signedIn(roster);
          await _open(tester, board, OoRecordHome.operation);
          await tester.tap(find.byTooltip('Edit alpha'));
          await tester.pumpAndSettle();
          await _showMore(tester, 'sources');
          await _type(tester, '${keyedPath('sources', name)}.repo', 'c/d');
          await tester.tap(find.text('Save'));
          await tester.pumpAndSettle();
          expect(roster.records['operations/alpha'], {
            'sources': {
              name: {'provider': 'github', 'repo': 'c/d', 'extra': 'e'},
              'other': {'provider': 'github', 'repo': 'z/z'},
            },
          });
        },
      );
    }

    testWidgets('a Station\'s own records are listed, edited and removed', (
      tester,
    ) async {
      final roster = FakeRoster(
        records: {
          'theaters/lab': {..._reached, 'workdir': '/global'},
          'theaters@station-a/lab': {..._reached, 'workdir': '/own'},
        },
      );
      final board = _signedIn(roster);
      await _open(tester, board, OoRecordHome.theater);
      expect(find.textContaining('/global'), findsOneWidget);
      await tester.tap(find.byKey(const Key('roster-scope')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Station station-a (1 override)').last);
      await tester.pumpAndSettle();
      expect(find.textContaining('/own'), findsOneWidget);
      expect(find.textContaining('/global'), findsNothing);

      await tester.tap(find.byTooltip('Edit lab'));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('record-form-scope')), findsOneWidget);
      await _type(tester, 'workdir', '/changed');
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(roster.records['theaters@station-a/lab'], {
        ..._reached,
        'workdir': '/changed',
      });
      expect(roster.records['theaters/lab'], {
        ..._reached,
        'workdir': '/global',
      });
      expect(roster.lastWrite.url.queryParameters['station'], 'station-a');

      await tester.tap(find.byTooltip('Remove lab'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Remove'));
      await tester.pumpAndSettle();
      expect(roster.records.containsKey('theaters@station-a/lab'), isFalse);
      expect(roster.records['theaters/lab'], {
        ..._reached,
        'workdir': '/global',
      });
    });

    testWidgets('a child shows the ceilings its parent locks and refuses a value past them '
        'before sending', (tester) async {
      final roster = FakeRoster(
        records: {
          'operations/P': {
            'locked': ['clearance', 'max_concurrent'],
            'clearance': 'field',
            'max_concurrent': 4,
          },
          'operations/C': {'parent': 'P', 'max_concurrent': 2},
        },
      );
      roster.effective['P'] = {
        'operation_id': 'P',
        'lineage': <String>[],
        'inherit': true,
        'definition': {'clearance': 'field', 'max_concurrent': 4},
        'origins': {'clearance': 'P', 'max_concurrent': 'P'},
        'locks_below': [
          {
            'key': 'clearance',
            'ancestor': 'P',
            'shown': 'field',
            'bound': {
              'kind': 'one_of',
              'allowed': ['desk', 'field'],
            },
          },
          {
            'key': 'max_concurrent',
            'ancestor': 'P',
            'shown': '4',
            'bound': {'kind': 'at_most', 'most': 4, 'usd': false},
          },
        ],
        'revision': '12',
      };
      final board = _signedIn(roster);
      await _open(
        tester,
        board,
        OoRecordHome.operation,
        size: const Size(1000, 6000),
      );
      await tester.tap(find.byTooltip('Edit C'));
      await tester.pumpAndSettle();
      expect(
        find.text('clearance: at most field, locked by P'),
        findsOneWidget,
      );
      expect(
        find.text('max_concurrent: at most 4, locked by P'),
        findsOneWidget,
      );
      await tester.ensureVisible(_field('clearance'));
      await tester.tap(_menu('clearance'));
      await tester.pumpAndSettle();
      expect(find.text('Locked by P at field'), findsOneWidget);
      await tester.tap(find.text('Desk: reads and reports').last);
      await tester.pumpAndSettle();
      // The limits are behind the section's "more".
      await _showMore(tester, 'limits');
      await _type(tester, 'max_concurrent', '9');
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(
        find.descendant(
          of: _field('max_concurrent'),
          matching: find.text('max_concurrent: at most 4, locked by P'),
        ),
        findsOneWidget,
      );
      expect(
        roster.requests.where((request) => request.method == 'PUT'),
        isEmpty,
        reason: 'nothing is sent',
      );
    });

    testWidgets('a refused revision shows on the card and in the editor', (
      tester,
    ) async {
      final roster = FakeRoster();
      final board = _signedIn(roster);
      board.stationBoard = StationBoardSummary.fromJson({
        'headquarters_station': 'station-a',
        'stations': [
          {
            'station_id': 'station-a',
            'healthy': true,
            'headquarters': true,
            'seen': 1000,
            'roles': ['control'],
            'running': 0,
            'capacity': 4,
            'operations': <String>[],
            'config': {
              'revision': '12',
              'refused': ['theaters: pool main names no account'],
            },
          },
        ],
      });
      await _open(tester, board, 'Stations');
      expect(
        find.byKey(const Key('station-config-refused-station-a')),
        findsOneWidget,
      );
      expect(find.textContaining('pool main names no account'), findsWidgets);

      await browserBackTo(tester, OoRecordHome.theater.route().location);
      await tester.tap(find.byKey(const Key('roster-scope')));
      await tester.pumpAndSettle();
      await tester.tap(find.textContaining('Station station-a').last);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Add'));
      await tester.pumpAndSettle();
      expect(
        find.descendant(
          of: find.byType(ShellDialog),
          matching: find.textContaining('refused: theaters: pool main'),
        ),
        findsOneWidget,
      );
    });

    testWidgets('a Theater outside the policy shows on its Station\'s card', (
      tester,
    ) async {
      final board = _signedIn(FakeRoster());
      board.stationBoard = StationBoardSummary.fromJson({
        'headquarters_station': 'station-a',
        'stations': [
          {
            'station_id': 'station-a',
            'healthy': true,
            'headquarters': true,
            'seen': 1000,
            'roles': ['control'],
            'running': 0,
            'capacity': 4,
            'operations': <String>[],
            'theaters': [
              {
                'id': 'lab',
                'access': 'ssh',
                'findings': [
                  settingFinding(
                    section: 'theater:lab',
                    key: 'trust_on_first_use',
                    value: 'true',
                    ruleValue: 'false',
                  ),
                ],
                'agents': 'auto',
                'egress': 'direct',
              },
            ],
          },
        ],
      });
      await _open(tester, board, 'Stations');
      expect(
        find.byKey(const Key('station-posture-station-a')),
        findsOneWidget,
      );
      expect(
        find.textContaining('lab: theater:lab trust_on_first_use = true'),
        findsWidgets,
      );
    });

    testWidgets('a search narrows the form to the settings it names', (
      tester,
    ) async {
      final board = _signedIn(
        FakeRoster(
          records: {
            'agents/007': {'clearance': '00'},
          },
        ),
      );
      await _open(tester, board, OoRecordHome.agent);
      await tester.tap(find.byTooltip('Edit 007'));
      await tester.pumpAndSettle();
      expect(_field('clearance'), findsOneWidget);
      expect(_field('description'), findsOneWidget);
      await tester.enterText(find.byKey(const Key('form-filter')), 'xyzzy');
      await tester.pumpAndSettle();
      expect(_field('clearance'), findsNothing);
      expect(_field('description'), findsNothing);
      await tester.enterText(find.byKey(const Key('form-filter')), 'clearance');
      await tester.pumpAndSettle();
      expectSearchLevel(tester, find.byKey(const Key('form-filter')));
      expect(_field('clearance'), findsOneWidget);
      expect(_field('description'), findsNothing);
    });

    testWidgets('modified only counts, lists and resets to the default', (
      tester,
    ) async {
      final board = _signedIn(
        FakeRoster(
          records: {
            'agents/007': {'clearance': '00'},
          },
        ),
      );
      await _open(tester, board, OoRecordHome.agent);
      await tester.tap(find.byTooltip('Edit 007'));
      await tester.pumpAndSettle();
      expect(find.text('Modified only (1)'), findsOneWidget);
      await tester.tap(find.byKey(const Key('form-modified-only')));
      await tester.pumpAndSettle();
      expect(_field('clearance'), findsOneWidget);
      expect(_field('description'), findsNothing);
      expect(find.byKey(const Key('form-modified-clearance')), findsOneWidget);
      await tester.tap(find.byKey(const Key('form-reset-clearance')));
      await tester.pumpAndSettle();
      expect(find.text('Modified only (0)'), findsOneWidget);
      expect(find.text('Every setting is at its default.'), findsOneWidget);
      expect(_field('clearance'), findsNothing);
    });

    testWidgets('a section folds away and counts what it holds modified', (
      tester,
    ) async {
      final board = _signedIn(
        FakeRoster(
          records: {
            'agents/007': {'clearance': '00'},
          },
        ),
      );
      await _open(tester, board, OoRecordHome.agent);
      await tester.tap(find.byTooltip('Edit 007'));
      await tester.pumpAndSettle();
      final chip = find.byWidgetPredicate(
        (widget) =>
            widget is ActionChip &&
            widget.key.toString().contains('form-section-chip-') &&
            (widget.label as Text).data!.contains('1 modified'),
      );
      expect(chip, findsOneWidget);
      expect(_field('clearance'), findsOneWidget);
      await tester.tap(chip);
      await tester.pumpAndSettle();
      expect(_field('clearance'), findsNothing);
      await tester.tap(chip);
      await tester.pumpAndSettle();
      expect(_field('clearance'), findsOneWidget);
    });

    testWidgets('the changes are read key by key before saving', (
      tester,
    ) async {
      final board = _signedIn(
        FakeRoster(
          records: {
            'agents/007': {'handler': 'claude'},
          },
        ),
      );
      await _open(tester, board, OoRecordHome.agent);
      await tester.tap(find.byTooltip('Edit 007'));
      await tester.pumpAndSettle();
      await _type(tester, 'description', 'x');
      await tester.ensureVisible(find.byKey(const Key('record-changes')));
      await tester.tap(find.text('Review changes (1)'));
      await tester.pumpAndSettle();
      expect(find.text('+ description = "x"'), findsOneWidget);
      // Which of the two is shown is the chosen segment, not a disabled button.
      final view = find.byKey(const Key('record-changes-view'));
      SegmentedButton<bool> segments() => tester.widget<SegmentedButton<bool>>(
        find.descendant(of: view, matching: find.byType(SegmentedButton<bool>)),
      );
      expect(segments().selected, {false});
      await tester.ensureVisible(view);
      await tester.tap(
        find.descendant(of: view, matching: find.text('As configuration')),
      );
      await tester.pumpAndSettle();
      expect(segments().selected, {true});
      // The review reads as configuration in any of the formats.
      String shown() => tester
          .widget<SelectableText>(find.byKey(const Key('record-text')))
          .data!;
      expect(shown(), contains('description = "x"'));
      await tester.tap(find.text('JSON'));
      await tester.pumpAndSettle();
      expect(shown(), contains('"description": "x"'));
      await tester.tap(find.text('YAML'));
      await tester.pumpAndSettle();
      expect(shown(), contains('description: x'));
    });

    for (final (label, actions, offered) in [
      (
        'who may name a stored secret is offered them',
        ['config.read', 'config.manage'],
        findsOneWidget,
      ),
      (
        'who may only list the secrets is offered none',
        ['config.read'],
        findsNothing,
      ),
    ]) {
      testWidgets(label, (tester) async {
        final board = _signedIn(
          FakeRoster(
            records: {
              'secrets/team-key': {'provider': 'file', 'key': 'team'},
            },
          ),
          config: {..._allFamilies, 'secrets': actions},
        );
        await _open(tester, board, OoRecordHome.loadout);
        await tester.tap(find.text('Add'));
        await tester.pumpAndSettle();
        await tester.ensureVisible(_field('secrets'));
        await tester.pumpAndSettle();
        expect(
          find.descendant(
            of: _field('secrets'),
            matching: find.text('team-key'),
          ),
          offered,
        );
      });
    }

    testWidgets('a reference field is searched by what is typed', (
      tester,
    ) async {
      final board = _signedIn(
        FakeRoster(
          records: {
            'sandboxes/strict': {'backend': 'bubblewrap'},
            'sandboxes/loose': {'backend': 'bubblewrap'},
          },
        ),
      );
      await _open(tester, board, OoRecordHome.loadout);
      await tester.tap(find.text('Add'));
      await tester.pumpAndSettle();
      await tester.ensureVisible(_field('sandbox'));
      await tester.pumpAndSettle();
      await tester.enterText(_box('sandbox'), 'str');
      await tester.pumpAndSettle();
      expect(find.text('strict'), findsOneWidget);
      expect(find.text('loose'), findsNothing);
    });
  });

  testWidgets(
    'the preview summarizes its sample records, opens them for a change and saves none',
    (tester) async {
      final board = MissionBoard(
        apiOrigin: Uri.parse('https://oo.example'),
        demo: true,
        pollInterval: null,
      );
      // The asset arrives on the real clock, which pumping does not advance.
      await tester.runAsync(() => board.loadRecordForm('agents'));
      await _open(tester, board, OoRecordHome.agent);
      await tester.pumpAndSettle();
      expect(find.textContaining('Handler: claude'), findsOneWidget);
      expect(find.text('Add'), findsOneWidget);
      expect(find.byTooltip('Edit 007'), findsOneWidget);
      expect(
        () => board.saveRosterRecord('agents', '007', {'handler': 'codex'}),
        throwsStateError,
        reason: 'the preview keeps nothing',
      );
    },
  );

  group('on their own pages', () {
    testWidgets('an Agent is added, edited and removed from Agents', (
      tester,
    ) async {
      final roster = FakeRoster(
        records: {
          'agents/007': {'handler': 'claude'},
        },
      );
      final board = _signedIn(roster);
      await _open(tester, board, 'Agents');
      await tester.tap(find.text('Add Agent'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byKey(const Key('record-form-key')), '009');
      await _type(tester, 'description', 'A new one');
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(roster.records['agents/009'], {'description': 'A new one'});
      expect(
        find.textContaining('Saved as roster revision 13'),
        findsOneWidget,
      );
      expect(find.text('Running it: station-a'), findsOneWidget);
      expect(find.text('Not yet: station-b'), findsOneWidget);
      expect(
        find.text('station-b: theaters.toml changed; restart it to apply'),
        findsOneWidget,
      );
    });

    testWidgets('an Operation is added from Operations, first what a first one '
        'needs and the rest folded', (tester) async {
      final roster = FakeRoster();
      final board = _signedIn(roster);
      await _open(tester, board, 'Operations');
      await tester.tap(find.text('Add Operation'));
      await tester.pumpAndSettle();
      expect(_field('path'), findsOneWidget);
      expect(_field('roster'), findsOneWidget);
      expect(
        _field('limit_fallback_secs'),
        findsNothing,
        reason: 'the rest is folded',
      );
      await tester.enterText(find.byKey(const Key('record-form-key')), 'NEW');
      await _type(tester, 'path', '/srv/new');
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(roster.records['operations/NEW'], {'path': '/srv/new'});
      expect(
        find.textContaining('Saved as roster revision 13'),
        findsOneWidget,
      );

      await tester.tap(find.byTooltip('Edit alpha'));
      await tester.pumpAndSettle();
      expect(
        find.textContaining('alpha is no longer in the roster'),
        findsOneWidget,
        reason: 'the page shows Operations the roster here does not hold',
      );
    });

    testWidgets('without roster.manage the pages offer no change', (
      tester,
    ) async {
      final board = _signedIn(FakeRoster(), actions: const ['roster.read']);
      await _open(tester, board, 'Operations');
      expect(find.text('Add Operation'), findsNothing);
      expect(find.byTooltip('Edit alpha'), findsNothing);
    });

    testWidgets('a roster that takes no edits offers none either', (
      tester,
    ) async {
      final board = _signedIn(FakeRoster(writable: false));
      await _open(tester, board, 'Operations');
      await tester.pumpAndSettle();
      expect(find.text('Add Operation'), findsNothing);
      expect(find.byTooltip('Remove alpha'), findsNothing);
    });
  });
}
