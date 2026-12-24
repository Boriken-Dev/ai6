import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/roster/record_editor.dart';

/// What opening a record and saving it writes, for every kind of record and every provider the
/// forms draw: the stored record when nothing was touched, and the same as the build before the
/// forms drew parts for the same edits (`test/fixtures/form_saves.json`, written by that build).

final _forms = jsonDecode(
  File('assets/record_forms.json').readAsStringSync(),
) as Map<String, dynamic>;

http.Response _json(Object? body, [int status = 200]) => http.Response(
  jsonEncode(body),
  status,
  headers: {'content-type': 'application/json'},
);

/// What the Stations report: providers with settings, one that takes none, account kinds.
const _reported = <String, Object?>{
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
      'kinds': ['ai6_secret'],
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
      'kinds': ['ai6_secret'],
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
      'kinds': ['ai6_secret'],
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
class _Roster {
  _Roster(this.id, Map<String, Object?> stored)
    : records = {id: Map<String, dynamic>.from(stored)};

  final String id;
  final Map<String, Map<String, dynamic>> records;

  /// Refuses the next write, once.
  bool refuseNext = false;

  http.Response answer(http.Request request) {
    final parts = request.url.pathSegments;
    final kind = parts[3];
    if (parts.length == 5 && parts[4] == 'schema') {
      return _json(_forms[kind]);
    }
    if (parts.length == 4) {
      return _json({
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
      return _json({'refused': 'not now', 'findings': <Object?>[]}, 422);
    }
    records['$kind/${parts[4]}'] = (jsonDecode(request.body) as Map)
        .cast<String, dynamic>();
    return _json({'revision': '13'});
  }
}

MissionBoard _board(_Roster roster) {
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    pollInterval: null,
    client: MockClient((request) async {
      if (request.url.path.startsWith('/v1/user/roster/')) {
        return roster.answer(request);
      }
      if (request.url.path == '/v1/user/providers') return _json(_reported);
      if (request.url.path == '/v1/user/models') return _json(const []);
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
    operations: const [],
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

Finder _field(String path) => find.byKey(Key('form-field-$path'));

Future<void> _type(WidgetTester tester, String path, String text) async {
  // A provider's field is at its own name in the old forms, and under its owner in the new.
  for (final candidate in path.split('|')) {
    if (_field(candidate).evaluate().isNotEmpty) {
      path = candidate;
      break;
    }
  }
  if (_field(path).evaluate().isEmpty) {
    final keys = [
      for (final element
          in find.byWidgetPredicate((widget) => widget.key is Key).evaluate())
        if (element.widget.key.toString().contains('form-field-'))
          element.widget.key.toString(),
    ];
    fail('no field $path among $keys');
  }
  await tester.ensureVisible(_field(path));
  await tester.pumpAndSettle();
  await tester.enterText(
    find.descendant(
      of: _field(path),
      matching: find.byType(EditableText),
      matchRoot: true,
    ),
    text,
  );
  await tester.pumpAndSettle();
}

Future<void> _choose(WidgetTester tester, String path, String label) async {
  await tester.ensureVisible(_field(path));
  await tester.tap(_field(path));
  await tester.pumpAndSettle();
  await tester.tap(find.text(label).last);
  await tester.pumpAndSettle();
}

typedef _Edit = Future<void> Function(WidgetTester tester);

class _Case {
  const _Case(this.kind, this.stored, {this.edits = const {}});

  final String kind;
  final Map<String, Object?> stored;

  /// Each named edit, applied to a freshly opened form, then saved.
  final Map<String, _Edit> edits;
}

/// What a person writing the same thing as the old forms did: the records a form is opened on.
final _cases = <String, _Case>{
  'agent with handler settings and routes': _Case(
    'agents',
    {
      'handler': 'claude',
      'handler_settings': {
        'allowed_tools': ['Read'],
      },
      'route': [
        {
          'handler': 'claude',
          'handler_settings': {
            'allowed_tools': ['Edit'],
          },
        },
        {'handler': 'codex'},
      ],
      'undrawn': 'kept',
    },
    edits: {
      'description': (tester) => _type(tester, 'description', 'Edited'),
      'handler to codex': (tester) =>
          _choose(tester, 'handler', 'Codex (codex)'),
      'handler to codex and back': (tester) async {
        await _choose(tester, 'handler', 'Codex (codex)');
        await _choose(tester, 'handler', 'Claude Code (claude)');
      },
    },
  ),
  'agent with settings and no handler': _Case(
    'agents',
    {
      'handler_settings': {'x': 1},
    },
    edits: {'description': (tester) => _type(tester, 'description', 'Edited')},
  ),
  'agent with a handler nobody reports': _Case(
    'agents',
    {
      'handler': 'mystery',
      'handler_settings': {'x': 1},
    },
    edits: {'description': (tester) => _type(tester, 'description', 'Edited')},
  ),
  'agent with a handler that takes no settings': _Case('agents', {
    'handler': 'codex',
    'handler_settings': {'a': 1},
  }),
  'agent with a handler that takes no settings, empty': _Case('agents', {
    'handler': 'codex',
    'handler_settings': <String, Object?>{},
  }),
  'theater by ssh': _Case(
    'theaters',
    {
      'access': {
        'transport': {
          'provider': 'ssh',
          'config': {'keepalive_secs': 45, 'extra': 'x'},
        },
      },
      'runner': {'address': 'keep-me'},
    },
    edits: {
      'keepalive': (tester) => _type(
        tester,
        'keepalive_secs|access.transport.config.keepalive_secs',
        '60',
      ),
      'to qemu': (tester) =>
          _choose(tester, 'access.transport.provider', 'QEMU (qemu)'),
      'to qemu, an image, and back': (tester) async {
        await _choose(tester, 'access.transport.provider', 'QEMU (qemu)');
        await _type(tester, 'image|access.transport.config.image', 'a.img');
        await _choose(tester, 'access.transport.provider', 'SSH (ssh)');
      },
    },
  ),
  'secret provider beside its name': _Case(
    'secret_providers',
    {'provider': 'file', 'root': '/run/secrets', 'other': 'kept'},
    edits: {
      'root': (tester) => _type(tester, 'root', '/run/other'),
      'to vault': (tester) => _choose(tester, 'provider', 'Vault (vault)'),
    },
  ),
  'secret provider nobody reports': _Case('secret_providers', {
    'provider': 'ghost',
    'root': '/x',
    'other': 'kept',
  }),
  'secret provider with a credential kept back': _Case(
    'secret_providers',
    {'provider': 'vault', 'address': 'a', 'token': '<redacted>'},
    edits: {'address': (tester) => _type(tester, 'address', 'b')},
  ),
  'operation with sources': _Case(
    'operations',
    {
      'sources': {
        'github': {'repo': 'a/b', 'extra': 'e'},
      },
    },
    edits: {
      'repo': (tester) async {
        final more = find.byKey(const Key('form-more-sources-false'));
        if (more.evaluate().isNotEmpty) {
          await tester.ensureVisible(more);
          await tester.tap(more);
          await tester.pumpAndSettle();
        }
        await _type(tester, 'repo|sources[github].repo', 'x/y');
      },
    },
  ),
  'operation with more sources': _Case('operations', {
    'sources': {
      'ghost': {'foo': 1},
      'tracker': {'provider': 'github', 'repo': 'c/d'},
    },
  }),
  'pool with accounts of every kind': _Case('pools', {
    'account': {
      'one': {
        'provider': 'anthropic_accounts',
        'kind': 'anthropic-api-key',
        'settings': {'base_url': 'https://x', 'api_key': '<redacted>'},
      },
      'two': {'kind': 'claude-oauth-token'},
      'three': {
        'kind': 'ghost-kind',
        'settings': {'q': 1},
      },
      'four': {
        'provider': 'other_accounts',
        'kind': 'test-gateway',
        'settings': {'region': 'r'},
      },
    },
  }),
  'unex with an authenticator': _Case('unex', {
    'authenticators': [
      {
        'provider': 'ldap',
        'config': {'bind_password': '<redacted>', 'url': 'u'},
      },
    ],
  }),
  for (final MapEntry(:key, :value) in {
    'operations': ('path', '/srv/alpha'),
    'agents': ('description', 'A case officer'),
    'roles': ('purpose', 'Runs cases'),
    'covers': ('description', 'Named'),
    'assistant': ('personal_repo', '/srv/{person}.git'),
    'charges': ('agent', 'M-00'),
    'theaters': ('workdir', '/work'),
    'sandboxes': ('backend', 'bubblewrap'),
    'overlays': ('path', '/overlays/house'),
    'secrets': ('env', 'TOKEN'),
  }.entries)
    'plain $key': _Case(key, {value.$1: value.$2}),
};

/// What the old forms saved for an edit, by case then edit; written by the old build.
final _recorded = () {
  final file = File('test/fixtures/form_saves.json');
  return file.existsSync()
      ? jsonDecode(file.readAsStringSync()) as Map<String, dynamic>
      : <String, dynamic>{};
}();

/// Where the old build writes what it saved; unset: compare with the record.
final _record = Platform.environment['OO_RECORD_SAVES'];
final _wrote = <String, Object?>{};

/// `value` as JSON with each map's keys in order: the order a record was written in says nothing.
String _canonical(Object? value) => jsonEncode(_sorted(value));

Object? _sorted(Object? value) => switch (value) {
  Map() => {
    for (final key in (value.keys.cast<String>().toList()..sort()))
      key: _sorted(value[key]),
  },
  List() => [for (final item in value) _sorted(item)],
  _ => value,
};

/// Edits the forms cannot make yet, and why: the Source\'s settings stand beside its name inside a
/// map entry, which guatiao_flutter 9b1c6c9a lays out nowhere (its finding
/// `a-form-part-beside-its-field-in-a-map-entry-is-not-laid-out`).
const _gaps = {'operation with sources | repo'};

/// Edits where the forms now write what the old build did not, and why.
const _better = <String, Object?>{};

void main() {
  _secretsNeverTravel();
  tearDownAll(() {
    final out = _record;
    if (out != null) {
      File(
        out,
      ).writeAsStringSync(const JsonEncoder.withIndent('  ').convert(_wrote));
    }
  });

  for (final MapEntry(key: name, value: one) in _cases.entries) {
    for (final edit in <String?>[null, ...one.edits.keys]) {
      final gap = _gaps.contains('$name | ${edit ?? ''}');
      testWidgets('$name: ${edit ?? 'saved as it was'}', (tester) async {
        final roster = await _openRecord(tester, one.kind, one.stored);
        if (edit != null) await one.edits[edit]!(tester);
        await tester.tap(find.text('Save'));
        await tester.pumpAndSettle();
        final saved = roster.records['${one.kind}/k']!;
        _wrote['$name | ${edit ?? ''}'] = saved;
        if (_record != null) return;
        if (edit == null) {
          final expected = _better['$name | '] ?? one.stored;
          expect(_canonical(saved), _canonical(expected));
        } else {
          final key = '$name | $edit';
          expect(
            _canonical(saved),
            _canonical(_better[key] ?? _recorded[key]),
            reason: 'what the old forms wrote for the same edit',
          );
        }
      }, skip: gap);
    }
  }
}

/// Opens the editor of the record `k` of `kind`, held by a roster that has `stored`.
Future<_Roster> _openRecord(
  WidgetTester tester,
  String kind,
  Map<String, Object?> stored,
) async {
  final roster = _Roster('$kind/k', stored);
  final board = _board(roster);
  addTearDown(board.dispose);
  tester.view.physicalSize = const Size(1000, 2400);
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

/// The one credential of the stored record, kept back by the gateway, and what two providers
/// that both take a `token` may do with it: whatever is done, it is never under the other.
void _secretsNeverTravel() {
  const kept = '<redacted>';
  const typed = 'typed-for-other';
  const own = {'provider': 'vault', 'address': 'a', 'token': kept};
  final vault = _choose;

  Future<Map<String, dynamic>> saved(
    WidgetTester tester,
    _Roster roster,
  ) async {
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    return roster.records['secret_providers/k']!;
  }

  group('a secret never travels', () {
    testWidgets('to another provider that has a field of the same name', (
      tester,
    ) async {
      final roster = await _openRecord(tester, 'secret_providers', own);
      await vault(tester, 'provider', 'Other (other)');
      expect(await saved(tester, roster), {'provider': 'other'});
    });

    testWidgets('typed for one, then back to the stored one', (tester) async {
      final roster = await _openRecord(tester, 'secret_providers', own);
      await vault(tester, 'provider', 'Other (other)');
      await _type(tester, 'token', typed);
      await vault(tester, 'provider', 'Vault (vault)');
      final record = await saved(tester, roster);
      expect(record, own, reason: 'the stored value, not what was typed');
      expect(jsonEncode(record), isNot(contains(typed)));
    });

    testWidgets('switching, saving, being refused and saving again', (
      tester,
    ) async {
      final roster = await _openRecord(tester, 'secret_providers', own);
      await vault(tester, 'provider', 'Other (other)');
      await _type(tester, 'token', typed);
      roster.refuseNext = true;
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      expect(roster.records['secret_providers/k'], own, reason: 'refused');
      await vault(tester, 'provider', 'Vault (vault)');
      roster.refuseNext = true;
      await tester.tap(find.text('Save'));
      await tester.pumpAndSettle();
      await vault(tester, 'provider', 'Other (other)');
      await vault(tester, 'provider', 'Vault (vault)');
      await vault(tester, 'provider', 'Other (other)');
      final record = await saved(tester, roster);
      expect(record, {'provider': 'other', 'token': typed});
      expect(jsonEncode(record), isNot(contains(kept)));
    });

    testWidgets('the placeholder is not written for a provider with no stored '
        'value', (tester) async {
      final roster = await _openRecord(tester, 'secret_providers', own);
      await vault(tester, 'provider', 'Other (other)');
      await vault(tester, 'provider', 'Vault (vault)');
      await vault(tester, 'provider', 'Other (other)');
      expect(await saved(tester, roster), {'provider': 'other'});
    });

    testWidgets('from the stored one of two that both hold one', (
      tester,
    ) async {
      final roster = await _openRecord(tester, 'secret_providers', {
        'provider': 'other',
        'region': 'r',
        'token': kept,
      });
      await vault(tester, 'provider', 'Vault (vault)');
      expect(await saved(tester, roster), {'provider': 'vault'});
    });
  });
}
