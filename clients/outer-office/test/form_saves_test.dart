import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'record_editor_harness.dart';

/// What opening a record and saving it writes, for every kind of record and every provider the
/// forms draw: the stored record when nothing was touched, and the same as the build before the
/// forms drew parts for the same edits (`test/fixtures/form_saves.json`, written by that build).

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
      'description': (tester) => typeInto(tester, 'description', 'Edited'),
      'handler to codex': (tester) =>
          chooseIn(tester, 'handler', 'Codex (codex)'),
      'handler to codex and back': (tester) async {
        await chooseIn(tester, 'handler', 'Codex (codex)');
        await chooseIn(tester, 'handler', 'Claude Code (claude)');
      },
    },
  ),
  'agent with settings and no handler': _Case(
    'agents',
    {
      'handler_settings': {'x': 1},
    },
    edits: {
      'description': (tester) => typeInto(tester, 'description', 'Edited'),
    },
  ),
  'agent with a handler nobody reports': _Case(
    'agents',
    {
      'handler': 'mystery',
      'handler_settings': {'x': 1},
    },
    edits: {
      'description': (tester) => typeInto(tester, 'description', 'Edited'),
    },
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
      'keepalive': (tester) => typeInto(
        tester,
        'keepalive_secs|access.transport.config.keepalive_secs',
        '60',
      ),
      'to qemu': (tester) =>
          chooseIn(tester, 'access.transport.provider', 'QEMU (qemu)'),
      'to qemu, an image, and back': (tester) async {
        await chooseIn(tester, 'access.transport.provider', 'QEMU (qemu)');
        await typeInto(tester, 'image|access.transport.config.image', 'a.img');
        await chooseIn(tester, 'access.transport.provider', 'SSH (ssh)');
      },
    },
  ),
  'secret provider beside its name': _Case(
    'secret_providers',
    {'provider': 'file', 'root': '/run/secrets', 'other': 'kept'},
    edits: {
      'root': (tester) => typeInto(tester, 'root', '/run/other'),
      'to vault': (tester) => chooseIn(tester, 'provider', 'Vault (vault)'),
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
    edits: {'address': (tester) => typeInto(tester, 'address', 'b')},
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
        await typeInto(tester, 'repo|sources[github].repo', 'x/y');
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
        final roster = await openRecord(tester, one.kind, one.stored);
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

/// The one credential of the stored record, kept back by the gateway, and what two providers
/// that both take a `token` may do with it: whatever is done, it is never under the other.
void _secretsNeverTravel() {
  const kept = '<redacted>';
  const typed = 'typed-for-other';
  const own = {'provider': 'vault', 'address': 'a', 'token': kept};
  final vault = chooseIn;

  Future<Map<String, dynamic>> saved(WidgetTester tester, Roster roster) async {
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    return roster.records['secret_providers/k']!;
  }

  group('a secret never travels', () {
    testWidgets('to another provider that has a field of the same name', (
      tester,
    ) async {
      final roster = await openRecord(tester, 'secret_providers', own);
      await vault(tester, 'provider', 'Other (other)');
      expect(await saved(tester, roster), {'provider': 'other'});
    });

    testWidgets('typed for one, then back to the stored one', (tester) async {
      final roster = await openRecord(tester, 'secret_providers', own);
      await vault(tester, 'provider', 'Other (other)');
      await typeInto(tester, 'token', typed);
      await vault(tester, 'provider', 'Vault (vault)');
      final record = await saved(tester, roster);
      expect(record, own, reason: 'the stored value, not what was typed');
      expect(jsonEncode(record), isNot(contains(typed)));
    });

    testWidgets('switching, saving, being refused and saving again', (
      tester,
    ) async {
      final roster = await openRecord(tester, 'secret_providers', own);
      await vault(tester, 'provider', 'Other (other)');
      await typeInto(tester, 'token', typed);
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
      final roster = await openRecord(tester, 'secret_providers', own);
      await vault(tester, 'provider', 'Other (other)');
      await vault(tester, 'provider', 'Vault (vault)');
      await vault(tester, 'provider', 'Other (other)');
      expect(await saved(tester, roster), {'provider': 'other'});
    });

    testWidgets('from the stored one of two that both hold one', (
      tester,
    ) async {
      final roster = await openRecord(tester, 'secret_providers', {
        'provider': 'other',
        'region': 'r',
        'token': kept,
      });
      await vault(tester, 'provider', 'Vault (vault)');
      expect(await saved(tester, roster), {'provider': 'vault'});
    });
  });
}
