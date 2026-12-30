import 'package:flutter_test/flutter_test.dart';
import 'package:caney_forms/caney_forms.dart' show CaneyForm;
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/forms/form_model.dart';
import 'package:outer_office/roster/provider_parts.dart';

/// What a field offers may depend on its neighbours: the slot says which.
void main() {
  testWidgets(
    'a field asks the handler beside it, a route\'s own for a route',
    (tester) async {
      final schema = <String, Object?>{
        'type': 'object',
        'properties': {
          'handler': {'type': 'string'},
          'model': {'type': 'string', 'format': 'used:model'},
          'route': {
            'type': 'array',
            'items': {
              'type': 'object',
              'properties': {
                'handler': {'type': 'string'},
                'model': {'type': 'string', 'format': 'used:model'},
              },
            },
          },
        },
      };
      final model = ooFormModel(
        schema: schema,
        value: {
          'handler': 'claude',
          'route': [
            {'handler': 'codex'},
            {},
          ],
        },
      );
      addTearDown(model.dispose);
      final asked = <String, String?>{};
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: CaneyForm(
                model: model,
                choicesFor: (slot) {
                  if (slot.format == 'used:model') {
                    asked[slot.path] = handlerNear(slot);
                  }
                  return null;
                },
              ),
            ),
          ),
        ),
      );
      expect(asked, {
        'model': 'claude',
        'route[0].model': 'codex',
        'route[1].model': null,
      });
    },
  );
}
