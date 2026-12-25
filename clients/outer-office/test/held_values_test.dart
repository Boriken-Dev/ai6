import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/forms/form_host.dart';
import 'package:outer_office/roster/provider_parts.dart';
import 'package:outer_office/roster/reported_providers.dart';

import 'record_editor_harness.dart';

const _kept = OoFormModel.redacted;

/// A record that names a secret provider, its settings beside the name or under a field of their
/// own, and a field that has nothing to do with either.
Map<String, Object?> _record({required bool flat}) => {
  'type': 'object',
  'properties': {
    'name': {'type': 'string', 'title': 'Name'},
    'provider': {'type': 'string', 'format': 'provider:ai6_secret'},
    'settings': {
      'type': 'object',
      'additionalProperties': {},
      'format': flat ? 'flat-settings-of:provider' : 'settings-of:provider',
    },
  },
};

OoFormModel _open(Map<String, Object?> stored, {required bool flat}) {
  final parts = ProviderParts(
    providers: ProvidersReport.fromJson({'providers': const []}),
    stored: stored,
  );
  final model = ooFormModel(
    schema: _record(flat: flat),
    value: stored,
    partFor: parts.partFor,
  );
  addTearDown(model.dispose);
  return model;
}

/// Every text of a provider's settings, held: in a field, in a list, in a map, and deeper.
const _allHeld = <String, Object?>{
  'token': _kept,
  'keys': [_kept, _kept, _kept],
  'env': {'A': _kept, 'B': _kept},
  'nested': {
    'list': [_kept],
    'map': {'k': _kept},
  },
  'port': 7,
  'plain': ['x', 'y'],
};

/// What the gateway keeps back of a record is held where it stands: the entries after a held one
/// stay where they are, and a provider no Station reports keeps all of its settings as stored.
void main() {
  test(
    'a list with one held entry in the middle keeps every entry in its place',
    () {
      final stored = {
        'name': 'a',
        'keys': ['first', _kept, 'third', 'fourth'],
      };
      final model = ooFormModel(
        schema: {
          'type': 'object',
          'properties': {
            'name': {'type': 'string'},
            'keys': {
              'type': 'array',
              'items': {'type': 'string', 'x-sensitive': true},
            },
          },
        },
        value: stored,
      );
      addTearDown(model.dispose);
      expect(model.holds('keys[1]'), isTrue);
      expect(model.value(), stored);
      model.setText('name', 'b');
      expect(model.value(), {...stored, 'name': 'b'});
      expect(model.value(placeholder: '[p]'), {
        'name': 'b',
        'keys': ['first', '[p]', 'third', 'fourth'],
      });
    },
  );

  test('lists and maps whose every text is held are kept as stored when '
      'another field is changed', () {
    const secret = {'type': 'string', 'x-sensitive': true};
    final stored = {
      'name': 'a',
      'keys': [_kept, _kept, _kept],
      'env': {'A': _kept, 'B': _kept},
      'groups': [
        {'k': _kept, 'plain': 'p'},
        {'k': _kept},
      ],
    };
    final model = ooFormModel(
      schema: {
        'type': 'object',
        'properties': {
          'name': {'type': 'string'},
          'keys': {'type': 'array', 'items': secret},
          'env': {'type': 'object', 'additionalProperties': secret},
          'groups': {
            'type': 'array',
            'items': {
              'type': 'object',
              'properties': {
                'k': secret,
                'plain': {'type': 'string'},
              },
            },
          },
        },
      },
      value: stored,
    );
    addTearDown(model.dispose);
    expect(model.check(placeholder: _kept), isEmpty);
    model.setText('name', 'b');
    expect(model.value(), {...stored, 'name': 'b'});
  });

  for (final flat in [true, false]) {
    final where = flat ? 'beside its name' : 'under its own field';
    Map<String, Object?> stored(Map<String, Object?> own) => flat
        ? {'name': 'a', 'provider': 'ghost', ...own}
        : {'name': 'a', 'provider': 'ghost', 'settings': own};

    test('a provider nobody reports, every text of it held, saves as stored '
        'with another field changed ($where)', () {
      final record = stored(_allHeld);
      final model = _open(record, flat: flat);
      expect(model.value(), record);
      model.setText('name', 'b');
      expect(model.value(), {...record, 'name': 'b'});
      expect(model.check(placeholder: _kept), isEmpty);
    });

    test('a provider nobody reports with some texts held keeps every other '
        'place as stored ($where)', () {
      final record = stored({
        'keys': ['one', _kept, 'three'],
        'env': {'A': 'a', 'B': _kept, 'C': 'c'},
      });
      final model = _open(record, flat: flat);
      model.setText('name', 'b');
      expect(model.value(), {...record, 'name': 'b'});
    });
  }

  testWidgets('a source nobody reports, every text of it held, is saved as it '
      'was when another source is changed', (tester) async {
    final record = <String, Object?>{
      'sources': {
        'ghost': _allHeld,
        'github': {'repo': 'a/b'},
      },
    };
    final roster = await openRecord(tester, 'operations', record);
    final more = find.byKey(const Key('form-more-sources-false'));
    if (more.evaluate().isNotEmpty) {
      await tester.ensureVisible(more);
      await tester.tap(more);
      await tester.pumpAndSettle();
    }
    await typeInto(tester, 'repo|sources[github].repo', 'x/y');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(roster.records['operations/k'], {
      'sources': {
        'ghost': _allHeld,
        'github': {'repo': 'x/y'},
      },
    });
  });

  testWidgets('a pool whose account of an unknown kind has every text held '
      'is saved as it was when another account is changed', (tester) async {
    final record = <String, Object?>{
      'account': {
        'three': {'kind': 'ghost-kind', 'settings': _allHeld},
        'four': {
          'provider': 'other_accounts',
          'kind': 'test-gateway',
          'settings': {'region': 'r'},
        },
      },
    };
    final roster = await openRecord(tester, 'pools', record);
    await typeInto(tester, 'region|account[four].settings.region', 'q');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(roster.records['pools/k'], {
      'account': {
        'three': {'kind': 'ghost-kind', 'settings': _allHeld},
        'four': {
          'provider': 'other_accounts',
          'kind': 'test-gateway',
          'settings': {'region': 'q'},
        },
      },
    });
  });

  test('a typed number past its bound is refused in words, with its unit', () {
    final model = ooFormModel(
      schema: {
        'type': 'object',
        'properties': {
          'wait': {
            'type': 'integer',
            'format': 'seconds',
            'title': 'Wait',
            'minimum': 1,
            'maximum': 100,
          },
          'floor': {'type': 'integer', 'title': 'Floor', 'minimum': 2},
          'size': {'type': 'integer', 'format': 'bytes', 'minimum': 1},
        },
      },
    );
    addTearDown(model.dispose);
    model.setText('wait', '0');
    model.setText('floor', '1');
    model.setText('size', '0');
    expect(model.check()['wait'], 'Between 1 and 100 seconds.');
    expect(model.check()['floor'], 'At least 2.');
    expect(model.check()['size'], 'At least 1 byte.');
    model.setText('wait', '101');
    expect(model.check()['wait'], 'Between 1 and 100 seconds.');
  });
}
