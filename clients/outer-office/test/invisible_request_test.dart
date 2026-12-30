// What a person signs shows what it is: a character that renders as nothing, in any word an Agent
// wrote into a request, is told wherever the word is drawn.
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/shell/oo_freshness.dart' show ooClock;

import 'green_ink_test.dart'
    show FakeGreenInk, openAdministration, pendingRequest, signedIn;
import 'shell_navigation.dart';
import 'tab_finders.dart';

/// The characters of [text] that must never reach the screen as they are.
const _raw = ['\u202E', '\u200B'];

/// Every run of text on the screen, as it is drawn.
Iterable<String> _drawn(WidgetTester tester) => tester
    .widgetList<RichText>(find.bySubtype<RichText>(skipOffstage: false))
    .map((text) => text.text.toPlainText());

void _noneRaw(WidgetTester tester) => expect(
  _drawn(tester).where((text) => _raw.any(text.contains)),
  isEmpty,
  reason: 'a character that renders as nothing is drawn as it is',
);

Future<FakeGreenInk> _open(
  WidgetTester tester,
  Map<String, Object?> changes,
) async {
  final gateway = FakeGreenInk()
    ..customRequest = {...pendingRequest(), ...changes};
  final board = await signedIn(gateway);
  addTearDown(board.dispose);
  await openAdministration(tester, board);
  await tester.tap(tabOf('Inbox'));
  await tester.pumpAndSettle();
  return gateway;
}

Future<void> _press(WidgetTester tester, String label) async {
  await tester.ensureVisible(find.text(label));
  await tester.pumpAndSettle();
  await tester.tap(find.text(label));
  await tester.pumpAndSettle();
}

void main() {
  final clock = ooClock;
  setUp(() => ooClock = () => DateTime.utc(2026, 12, 23, 12));
  tearDown(() => ooClock = clock);

  for (final (name, branch, shown) in const [
    ('a right-to-left override', 'rel\u202Eniam', 'rel<U+202E>niam'),
    ('a zero-width space', 'ma\u200Bin', 'ma<U+200B>in'),
  ]) {
    final changes = {
      'scope': {'kind': 'push', 'target': 'origin:refs/heads/$branch'},
    };

    testWidgets('$name in a branch is told on the card', (tester) async {
      await _open(tester, changes);

      expect(find.text('Let 007 push $shown'), findsOneWidget);
      expect(find.text('origin:refs/heads/$shown'), findsOneWidget);
      _noneRaw(tester);
    });

    testWidgets('$name in a branch is told where it is signed and refused', (
      tester,
    ) async {
      await _open(tester, changes);

      for (final (button, verb) in const [
        ('Review and sign…', 'Let'),
        ('Reject…', 'Refuse'),
      ]) {
        await _press(tester, button);
        expect(
          find.text(
            '$verb 007 push origin:refs/heads/$shown in Mission mission-007.',
          ),
          findsOneWidget,
        );
        _noneRaw(tester);
        await _press(tester, 'Cancel');
      }
    });

    testWidgets('$name in a branch is told on the Runs row', (tester) async {
      await _open(tester, changes);
      await openPage(tester, 'Runs');

      expect(
        find.text('007 wants to push origin:refs/heads/$shown'),
        findsOneWidget,
      );
      _noneRaw(tester);
    });
  }

  testWidgets(
    'an option\'s title and target, and the Agent\'s name, are told',
    (tester) async {
      await _open(tester, {
        'agent': '0\u200B7',
        'options': [
          {
            'id': 'staging',
            'title': 'Push sta\u200Bging',
            'target': 'origin:refs/heads/sta\u202Eging',
          },
        ],
        'recommended': 'sta\u200Bging',
        'on_expiry': 'enact_recommendation',
      });
      expect(find.text('Agent 0<U+200B>7'), findsOneWidget);
      _noneRaw(tester);

      await tester.ensureVisible(find.byType(Radio<String>));
      await tester.pumpAndSettle();
      await tester.tap(find.byType(Radio<String>));
      await tester.pumpAndSettle();
      await _press(tester, 'Review and sign…');
      expect(
        find.textContaining(
          'Let 0<U+200B>7 push Push sta<U+200B>ging '
          '(origin:refs/heads/sta<U+202E>ging)',
        ),
        findsOneWidget,
      );
      _noneRaw(tester);
    },
  );

  testWidgets('a form that holds such a character says so above it', (
    tester,
  ) async {
    await _open(tester, {
      'form': {
        'type': 'object',
        'properties': {
          'branch': {
            'type': 'string',
            'title': 'Branch',
            'default': 'ma\u200Bin',
          },
        },
      },
    });

    expect(
      find.text(
        'The form holds characters that render as nothing: ma<U+200B>in',
      ),
      findsOneWidget,
    );
  });

  testWidgets('the dialogs that send a request back tell it too', (
    tester,
  ) async {
    await _open(tester, {
      'scope': {'kind': 'push', 'target': 'origin:refs/heads/ma\u200Bin'},
    });
    for (final button in const ['Rework…', 'Talk it over…']) {
      await _press(tester, button);
      expect(
        find.textContaining('origin:refs/heads/ma<U+200B>in'),
        findsWidgets,
      );
      _noneRaw(tester);
      await _press(tester, 'Cancel');
    }
  });
}
