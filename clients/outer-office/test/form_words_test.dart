import 'package:flutter_test/flutter_test.dart';
import 'package:caney_forms/caney_forms.dart' show CaneyForm;
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/forms/form_model.dart';

/// A number the gateway's schema gives a unit by its `format` shows that unit, with no hint from
/// the form: the app writes none.
void main() {
  heldInTheRecord();
  testWidgets('seconds and bytes come from the format', (tester) async {
    final model = ooFormModel(
      schema: {
        'type': 'object',
        'properties': {
          'wait': {'type': 'number', 'format': 'seconds', 'title': 'Wait'},
          'size': {'type': 'integer', 'format': 'bytes', 'title': 'Size'},
          'count': {'type': 'integer', 'title': 'Count'},
        },
      },
    );
    addTearDown(model.dispose);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(body: CaneyForm(model: model)),
      ),
    );
    expect(find.text('seconds'), findsOneWidget);
    expect(find.text('bytes'), findsOneWidget);
  });
}

/// What the gateway keeps back of the record itself is held, in a group or a list too.
void heldInTheRecord() {
  test('a secret the gateway shows as redacted is held, at any depth', () {
    final model = ooFormModel(
      schema: {
        'type': 'object',
        'properties': {
          'token': {'type': 'string', 'x-sensitive': true},
          'one': {
            'type': 'object',
            'properties': {
              'key': {'type': 'string', 'x-sensitive': true},
            },
          },
          'many': {
            'type': 'array',
            'items': {
              'type': 'object',
              'properties': {
                'key': {'type': 'string', 'x-sensitive': true},
              },
            },
          },
        },
      },
      value: {
        'token': OoFormModel.redacted,
        'one': {'key': OoFormModel.redacted},
        'many': [
          {'key': OoFormModel.redacted},
          {'key': 'plain'},
        ],
      },
    );
    addTearDown(model.dispose);
    expect(model.holds('token'), isTrue);
    expect(model.holds('one.key'), isTrue);
    expect(model.holds('many[0].key'), isTrue);
    expect(model.value(placeholder: '[p]'), {
      'token': '[p]',
      'one': {'key': '[p]'},
      'many': [
        {'key': '[p]'},
        {'key': 'plain'},
      ],
    });
  });
}
