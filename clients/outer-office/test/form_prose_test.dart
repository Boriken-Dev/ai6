import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/forms/form_host.dart';
import 'package:outer_office/widgets/oo_inline.dart';

/// A form's help has code in it: it is drawn as code, as everywhere in the app.
void main() {
  testWidgets(
    'a help with a code span is drawn by OoInline, with no backticks',
    (tester) async {
      final model = ooFormModel(
        schema: {
          'type': 'object',
          'properties': {
            'wait': {
              'type': 'integer',
              'title': 'Wait',
              'description':
                  'Seconds; `0` waits for ever, see `retry_max_delay`.',
            },
          },
        },
      );
      addTearDown(model.dispose);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(body: OoFormView(model: model)),
        ),
      );
      expect(find.byType(OoInline), findsWidgets);
      expect(find.textContaining('`', findRichText: true), findsNothing);
      expect(
        find.textContaining('retry_max_delay', findRichText: true),
        findsOneWidget,
      );
    },
  );
}
