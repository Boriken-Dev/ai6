import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/forms/form_host.dart';

import 'record_editor_harness.dart';

/// Every path the app names is written as the form writes it: a member of a group `a.b`, an
/// entry of a map `a[b]` (`a["b"]` when the name needs quoting). A path in another spelling is
/// not the field the form means: a held secret would show as empty and be written over.
/// Opens the section `id` of the form, behind More settings, when it is closed.
Future<void> more(WidgetTester tester, String id) async {
  final button = find.byKey(Key('form-more-$id-false'));
  if (button.evaluate().isEmpty) return;
  await tester.ensureVisible(button);
  await tester.tap(button);
  await tester.pumpAndSettle();
}

void main() {
  const names = ['github', 'a.b', 'my repo', 'say "hi"', '"quoted"', 'x[0]'];

  group('held', () {
    final schema = {
      'type': 'object',
      'properties': {
        'sources': {
          'type': 'object',
          'additionalProperties': {
            'type': 'object',
            'properties': {
              'repo': {'type': 'string'},
              'token': {'type': 'string', 'x-sensitive': true},
            },
          },
        },
        'env': {
          'type': 'object',
          'additionalProperties': {'type': 'string', 'x-sensitive': true},
        },
        'one': {
          'type': 'object',
          'properties': {
            'key': {'type': 'string', 'x-sensitive': true},
          },
        },
      },
    };
    final value = {
      'sources': {
        for (final name in names)
          name: {'repo': 'a/b', 'token': OoFormModel.redacted},
      },
      'env': {for (final name in names) name: OoFormModel.redacted},
      'one': {'key': OoFormModel.redacted},
    };

    test('a map\'s entry is named as the form names it', () {
      final held = heldPaths(FieldSchema(schema), value);
      expect(held, [
        for (final name in names) '${keyedPath('sources', name)}.token',
        for (final name in names) keyedPath('env', name),
        'one.key',
      ]);
    });

    test('the form holds each of them, and writes each back as it came', () {
      final model = ooFormModel(schema: schema, value: value);
      addTearDown(model.dispose);
      for (final name in names) {
        expect(
          model.holds('${keyedPath('sources', name)}.token'),
          isTrue,
          reason: 'sources $name',
        );
        expect(
          model.holds(keyedPath('env', name)),
          isTrue,
          reason: 'env $name',
        );
      }
      expect(model.value(), value);
    });
  });

  group('problems', () {
    for (final name in ['a.b', 'my repo', 'say "hi"']) {
      testWidgets('a field of the entry $name that does not read is marked', (
        tester,
      ) async {
        final path = '${keyedPath('account', name)}.priority';
        final account = {
          'kind': 'ghost-kind',
          'settings': {'q': 1},
        };
        final roster = await openRecord(tester, 'pools', {
          'account': {name: account},
        });
        await typeInto(tester, path, 'not a number');
        await tester.tap(find.text('Save'));
        await tester.pumpAndSettle();
        expect(find.text('Some fields need another look.'), findsOneWidget);
        expect(
          find.descendant(
            of: fieldAt(path),
            matching: find.text('A whole number, please.'),
          ),
          findsOneWidget,
          reason: 'the problem is shown on the field the form names',
        );
        await typeInto(tester, path, '4');
        await tester.tap(find.text('Save'));
        await tester.pumpAndSettle();
        expect(roster.records['pools/k'], {
          'account': {
            name: {...account, 'priority': 4},
          },
        });
      });
    }
  });

  group('unavailable', () {
    for (final name in ['a.b', 'my repo', 'say "hi"']) {
      testWidgets('a reason shows on the entry $name of a map', (tester) async {
        final model = ooFormModel(
          schema: {
            'type': 'object',
            'properties': {
              'env': {
                'type': 'object',
                'additionalProperties': {'type': 'string'},
              },
            },
          },
          value: {
            'env': {name: 'x', 'plain': 'y'},
          },
        );
        addTearDown(model.dispose);
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SingleChildScrollView(
                child: OoFormView(
                  model: model,
                  unavailable: {keyedPath('env', name): 'Locked by the parent'},
                ),
              ),
            ),
          ),
        );
        expect(find.text('Locked by the parent'), findsOneWidget);
      });
    }
  });

  group('a secret in the review of changes', () {
    for (final name in ['a.b', 'my repo', 'say "hi"']) {
      testWidgets('is hidden in the entry $name of a map', (tester) async {
        await openRecord(
          tester,
          'operations',
          {
            'sources': {
              name: {'provider': 'vaulted', 'token': OoFormModel.redacted},
            },
          },
          providers: {
            ...reportedProviders,
            'providers': [
              ...(reportedProviders['providers']! as List),
              {
                'id': 'vaulted',
                'name': 'Vaulted',
                'kinds': ['ai6_source'],
                'hosts': ['station-a'],
                'schema': {
                  'type': 'object',
                  'properties': {
                    'token': {
                      'type': 'string',
                      'title': 'Token',
                      'x-sensitive': true,
                    },
                  },
                },
              },
            ],
          },
        );
        await more(tester, 'sources');
        await typeInto(
          tester,
          '${keyedPath('sources', name)}.token',
          'topsecret',
        );
        await tester.ensureVisible(find.byKey(const Key('record-changes')));
        await tester.tap(find.byKey(const Key('record-changes')));
        await tester.pumpAndSettle();
        final review = find.byKey(const Key('record-changes'));
        expect(
          find.descendant(
            of: review,
            matching: find.textContaining('topsecret'),
          ),
          findsNothing,
        );
        expect(
          find.descendant(
            of: review,
            matching: find.textContaining('(hidden)'),
          ),
          findsOneWidget,
        );
      });
    }
  });
}
