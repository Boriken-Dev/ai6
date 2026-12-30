import 'package:flutter_test/flutter_test.dart';
import 'package:caney_forms/caney_forms.dart' show CaneyForm;
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/forms/form_model.dart';

const _held = 'Set; type to replace it';

/// Whether a person sees [text]: it is there, and nothing fades it out behind its label.
bool _seen(WidgetTester tester, String text) {
  final found = find.text(text);
  if (found.evaluate().isEmpty) return false;
  return tester
      .widgetList<AnimatedOpacity>(
        find.ancestor(of: found.first, matching: find.byType(AnimatedOpacity)),
      )
      .every((fade) => fade.opacity == 1);
}

/// What the gateway keeps back is seen to be held before anybody clicks its box.
void main() {
  const secret = {
    'type': 'string',
    'title': 'Client secret',
    'x-sensitive': true,
  };
  const inAMap = {
    'type': 'object',
    'title': 'Environment',
    'additionalProperties': {
      'type': 'object',
      'properties': {
        'url': {'type': 'string', 'title': 'Address'},
        'token': secret,
      },
    },
  };
  for (final (where, field, path, stored) in [
    (
      'a field of its own',
      secret,
      'at',
      {'at': OoFormModel.redacted} as Map<String, Object?>,
    ),
    (
      "a map's entry",
      inAMap,
      'at[main].token',
      {
        'at': {
          'main': {'url': 'https://a.example', 'token': OoFormModel.redacted},
        },
      },
    ),
  ]) {
    testWidgets('a held secret in $where says it is set, untouched', (
      tester,
    ) async {
      final model = ooFormModel(
        schema: {
          'type': 'object',
          'properties': {'at': field},
        },
        value: stored,
      );
      addTearDown(model.dispose);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(body: CaneyForm(model: model)),
        ),
      );
      await tester.pumpAndSettle();
      expect(
        FocusManager.instance.primaryFocus?.context?.widget,
        isNot(isA<EditableText>()),
      );
      expect(_seen(tester, _held), isTrue);
      expect(find.textContaining(OoFormModel.redacted), findsNothing);

      model.clearSecret(path);
      await tester.pumpAndSettle();
      expect(_seen(tester, _held), isFalse, reason: 'cleared, it looks empty');

      model.keepSecret(path);
      await tester.pumpAndSettle();
      expect(_seen(tester, _held), isTrue, reason: 'undone, it is held again');
    });
  }
}
