import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/assistant_controller.dart';
import 'package:outer_office/assistant/own_agent_chat.dart';
import 'package:outer_office/theme/oo_theme.dart';

/// Moneypenny's request for a tool is the package's card with allow once first, in the app's
/// words, and what the answers send is what the old buttons sent.
AssistantEntry _ask(String id, {String status = 'pending'}) => AssistantEntry(
  role: 'permission',
  text: 'Run the tests',
  at: 1,
  data: {
    'id': id,
    'title': 'Run the tests',
    'kind': 'execute',
    'input': 'cargo test',
    'status': status,
    'allow_label': 'Allow once',
    'refuse_label': 'Refuse',
  },
);

Future<void> _show(
  WidgetTester tester,
  AssistantEntry entry,
  List<(String, bool)> answers,
) => tester.pumpWidget(
  MaterialApp(
    theme: ooTheme(OoThemeId.classic),
    home: Scaffold(
      body: SingleChildScrollView(
        child: PermissionRequestCard(
          entry: entry,
          onAnswer: (id, {required allow}) => answers.add((id, allow)),
        ),
      ),
    ),
  ),
);

void main() {
  testWidgets('allow once is the filled answer, Refuse is Deny, nothing else', (
    tester,
  ) async {
    final answers = <(String, bool)>[];
    await _show(tester, _ask('a1'), answers);
    await tester.pumpAndSettle();
    expect(
      find.descendant(
        of: find.byKey(const ValueKey('permission-primary')),
        matching: find.text('Allow once'),
      ),
      findsOneWidget,
    );
    expect(
      find.descendant(
        of: find.byKey(const ValueKey('permission-deny')),
        matching: find.text('Refuse'),
      ),
      findsOneWidget,
    );
    expect(find.text('Your agent asks to use a tool'), findsOneWidget);
    expect(find.text('cargo test'), findsOneWidget);
    expect(
      find.byKey(const ValueKey('permission-more')),
      findsNothing,
      reason: 'no lasting answer is offered: nothing under More choices',
    );
    await tester.tap(find.byKey(const ValueKey('permission-primary')));
    await tester.pump();
    await tester.tap(
      find.byKey(const ValueKey('permission-primary')),
      warnIfMissed: false,
    );
    await tester.pump();
    expect(answers, [('a1', true)], reason: 'one answer, once');
  });

  testWidgets('Refuse answers with allow false', (tester) async {
    final answers = <(String, bool)>[];
    await _show(tester, _ask('a2'), answers);
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('permission-deny')));
    await tester.pump();
    expect(answers, [('a2', false)]);
  });

  testWidgets('a second request that is alike has its answers on again', (
    tester,
  ) async {
    final answers = <(String, bool)>[];
    await _show(tester, _ask('b1'), answers);
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('permission-primary')));
    await tester.pump();
    // The first is answered and goes; the next asks for the same thing.
    await _show(tester, _ask('b2'), answers);
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('permission-primary')));
    await tester.pump();
    expect(answers, [('b1', true), ('b2', true)]);
  });

  testWidgets('a request that has been answered is told in a line', (
    tester,
  ) async {
    await _show(tester, _ask('c1', status: 'allowed'), []);
    expect(find.text('Allowed'), findsOneWidget);
    expect(find.byKey(const ValueKey('permission-primary')), findsNothing);
  });
}
