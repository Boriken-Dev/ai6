import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/green_ink/green_ink_page.dart'
    show GreenInkRequestSummary, GreenInkRequestView;
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/oo_freshness.dart' show ooClock, ooDayTime;
import 'package:outer_office/theme/oo_code.dart';
import 'package:outer_office/theme/oo_tokens.dart';

import 'green_ink_test.dart' show FakeGreenInk, pendingRequest, signedIn;

/// Local time, so that "tomorrow" is the same wherever the test runs.
double _local(int day, int hour, int minute) =>
    DateTime(2026, 12, day, hour, minute).millisecondsSinceEpoch / 1000;

Future<void> _card(WidgetTester tester, Map<String, Object?> request) async {
  final board = await signedIn(FakeGreenInk());
  addTearDown(board.dispose);
  tester.view.physicalSize = const Size(420, 900);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    boardThemedApp(
      board,
      title: 'Card',
      home: Scaffold(
        body: SingleChildScrollView(
          child: GreenInkRequestView(
            board: board,
            request: GreenInkRequestSummary.fromJson(request),
            operationId: 'G',
            onDone: (_) {},
          ),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
}

/// The name and the value of a row of the card stand on one line, the value to the right.
void _expectRow(WidgetTester tester, String name, String value) {
  expect(find.text(name), findsOneWidget);
  expect(find.text(value), findsOneWidget);
  final (label, said) = (find.text(name), find.text(value));
  expect(tester.getTopLeft(said).dy, tester.getTopLeft(label).dy);
  expect(
    tester.getTopLeft(said).dx,
    greaterThanOrEqualTo(tester.getTopRight(label).dx),
  );
}

void main() {
  final clock = ooClock;
  setUp(() => ooClock = () => DateTime(2026, 12, 23, 14));
  tearDown(() => ooClock = clock);

  testWidgets('a request to push a branch says who and what, and what happens '
      'if nobody signs and its revision in rows', (tester) async {
    await _card(tester, {...pendingRequest(), 'expires_at': _local(24, 12, 2)});
    expect(find.text('Let 007 push main'), findsOneWidget);
    final target = tester.widget<Text>(find.text('origin:refs/heads/main'));
    expect(target.style?.fontFamily, ooCodeFamily);
    expect(find.text('007\'s words'), findsOneWidget);
    _expectRow(
      tester,
      'If nobody signs',
      'Parked, not refused, tomorrow at 12:02',
    );
    _expectRow(tester, 'Revision', '1');
    expect(find.textContaining('on expiry'), findsNothing);
    final card = find.byType(Card).first;
    final shape = tester.widget<Card>(card).shape! as OutlinedBorder;
    expect(shape.side.color, OoTokens.of(tester.element(card)).warning);
  });

  testWidgets('a request that never expires says it waits, and gives no time', (
    tester,
  ) async {
    await _card(tester, {...pendingRequest(), 'expires_at': 0});
    _expectRow(tester, 'If nobody signs', 'It waits: there is no deadline');
    expect(find.textContaining(' at '), findsNothing);
  });

  for (final (what, request, title) in [
    (
      'another kind',
      {
        'scope': {'kind': 'merge', 'target': 'PR 42'},
      },
      'merge · PR 42',
    ),
    (
      'a push of something that is not a branch',
      {
        'scope': {'kind': 'push', 'target': 'origin:refs/tags/v1'},
      },
      'push · origin:refs/tags/v1',
    ),
    (
      'a push whose options name their own targets',
      {
        'options': [
          {
            'id': 'staging',
            'title': 'Staging first',
            'target': 'origin:refs/heads/staging',
          },
        ],
      },
      'push · origin:refs/heads/main',
    ),
  ]) {
    testWidgets('$what keeps its kind and target as its title', (tester) async {
      await _card(tester, {...pendingRequest(), ...request});
      expect(find.text(title), findsOneWidget);
      expect(find.textContaining('Let 007'), findsNothing);
    });
  }

  test('a deadline is said by its day and minute', () {
    expect(ooDayTime(_local(23, 23, 59)), 'today at 23:59');
    expect(ooDayTime(_local(24, 0, 0)), 'tomorrow at 00:00');
    expect(ooDayTime(_local(22, 9, 5)), 'yesterday at 09:05');
    expect(ooDayTime(_local(30, 12, 2)), '2026-12-30 at 12:02');
  });
}
