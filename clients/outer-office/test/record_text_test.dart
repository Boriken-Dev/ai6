import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/forms/form_model.dart';
import 'package:outer_office/roster/record_text.dart';
import 'package:outer_office/settings/oo_config.dart';
import 'package:outer_office/wire/vocabularies.dart';

final _forms = jsonDecode(
  File('assets/record_forms.json').readAsStringSync(),
) as Map<String, dynamic>;

/// The kinds of record the gateway gives a form: the others of the file are editors inside one.
final _kinds = [
  for (final kind in _forms.keys)
    if (!{
      'agent_roles',
      'access_roles',
      'access_rules',
      'accounts',
      'account_groups',
    }.contains(kind))
      kind,
];

RecordFormSpec _spec(String kind) =>
    RecordFormSpec.fromJson(_forms[kind] as Map<String, dynamic>);

void main() {
  _leftOutTests();
  test(
    'every kind of record has the table its configuration files file it under',
    () {
      expect(_kinds, isNotEmpty);
      for (final kind in _kinds) {
        expect(
          Vocabularies.bundled.recordTables.contains(kind),
          isTrue,
          reason: kind,
        );
      }
    },
  );

  test('a family is a table of records, a singleton its own table, a library an entry', () {
    for (final kind in _kinds) {
      final spec = _spec(kind);
      final document = recordDocument(
        kind: kind,
        recordKey: 'k',
        definition: {'a': 1},
        schema: FieldSchema(spec.schema),
        singleton: spec.fixedKey != null,
      );
      final table = Vocabularies.bundled.recordTables.label(kind);
      if (kind == 'plugins') {
        expect(document, {
          'library': [
            {'file': 'k', 'a': 1},
          ],
        });
      } else if (spec.fixedKey != null) {
        expect(document, {
          table: {'a': 1},
        }, reason: kind);
      } else {
        expect(document, {
          table: {
            'k': {'a': 1},
          },
        }, reason: kind);
      }
    }
  });

  test('a key with no value is left out, however deep, and every format reads the rest back', () {
    final spec = _spec('agents');
    for (final format in RecordTextFormat.values) {
      final text = recordConfigurationText(
        kind: 'agents',
        recordKey: '007',
        definition: {
          'handler': 'claude',
          'model': null,
          'env': {'A': 'b', 'C': null},
          'route': [
            {'handler': 'codex', 'model': null},
          ],
        },
        schema: FieldSchema(spec.schema),
        format: format,
      );
      expect(readConfig(text, path: 'agents.${format.format.name}'), {
        'agent': {
          '007': {
            'handler': 'claude',
            'env': {'A': 'b'},
            'route': [
              {'handler': 'codex'},
            ],
          },
        },
      }, reason: format.label);
    }
  });

  test('a record a format cannot hold is told so, not shown wrongly', () {
    final text = recordConfigurationText(
      kind: 'agents',
      recordKey: '007',
      definition: {
        'ratio': [double.infinity],
      },
      schema: FieldSchema(_spec('agents').schema),
      format: RecordTextFormat.yaml,
    );
    expect(text, startsWith('This record has no YAML form'));
  });
}

void _leftOutTests() {
  final schema = FieldSchema({
    'type': 'object',
    'properties': {
      'session': {'type': 'string', 'writeOnly': true, 'x-sensitive': true},
      'server': {'type': 'string'},
    },
  });

  test('what the document leaves out for being a secret is named', () {
    final left = recordLeftOut(
      definition: {
        'session': 'abc',
        'server': 'https://vault.example',
        'empty': null,
        'nested': {'token': 'x', 'plain': 1},
      },
      schema: schema,
      secret: (steps) => steps.last == 'token' || steps.last == 'session',
    );
    expect(left, ['session', 'nested.token']);
  });

  test(
    'a value the gateway keeps back is a secret, whatever the schema says',
    () {
      final definition = {
        'provider': 'bitwarden',
        'client_secret': OoFormModel.redacted,
        'steps': ['one', OoFormModel.redacted],
        'servers': {
          'main': {
            'url': 'https://a.example',
            'pass phrase': OoFormModel.redacted,
          },
        },
        'env': {'0': OoFormModel.redacted},
        'accounts': [
          {'name': 'one', 'key': OoFormModel.redacted},
        ],
      };
      expect(recordLeftOut(definition: definition, schema: schema), [
        'client_secret',
        'steps.1',
        'servers.main.pass phrase',
        'env.0',
        'accounts.0.key',
      ]);
      final text = recordConfigurationText(
        kind: 'secret_providers',
        recordKey: 'bitwarden-main',
        definition: definition,
        schema: schema,
      );
      expect(text, isNot(contains(OoFormModel.redacted)));
      expect(text, contains('bitwarden'));
    },
  );

  testWidgets('the text says under it what was left out, apart from the copy', (
    tester,
  ) async {
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: RecordTextView(
            text: (format) => 'server = "a"',
            leftOut: const ['session'],
          ),
        ),
      ),
    );
    expect(find.text('Left out: session (hidden)'), findsOneWidget);
    final copied = tester.widget<SelectableText>(
      find.byKey(const Key('record-text')),
    );
    expect(copied.data, 'server = "a"');
  });

  testWidgets('nothing is said when nothing was left out', (tester) async {
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(body: RecordTextView(text: (format) => 'a = 1')),
      ),
    );
    expect(find.byKey(const Key('record-left-out')), findsNothing);
  });

  testWidgets(
    'the formats are a menu where they do not fit beside each other',
    (tester) async {
      Future<void> show(double width) => tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Align(
              alignment: Alignment.topLeft,
              child: SizedBox(
                width: width,
                child: RecordTextView(text: (format) => 'as ${format.label}'),
              ),
            ),
          ),
        ),
      );
      await show(600);
      expect(find.byType(SegmentedButton<RecordTextFormat>), findsOneWidget);

      await show(200);
      expect(find.byType(SegmentedButton<RecordTextFormat>), findsNothing);
      expect(find.text('as cfg'), findsOneWidget);
      await tester.tap(find.widgetWithText(OutlinedButton, 'cfg'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('JSON'));
      await tester.pumpAndSettle();
      expect(find.text('as JSON'), findsOneWidget, reason: 'the menu chose it');
      expect(find.widgetWithText(OutlinedButton, 'JSON'), findsOneWidget);
    },
  );
}
