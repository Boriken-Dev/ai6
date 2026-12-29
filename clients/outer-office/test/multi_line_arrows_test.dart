import 'package:caney/shell.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/assistant_controller.dart';
import 'package:outer_office/assistant/chat_layout.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/routes/oo_route.dart';
import 'package:outer_office/shell/oo_shell.dart';

import 'polish_test.dart' show FakeChannel, atSize, signedIn;

Future<void> arrows(WidgetTester tester, Finder field, String what) async {
  await tester.tap(field);
  await tester.enterText(field, 'one\ntwo\nthree');
  await tester.pump();
  int caret() => tester
      .state<EditableTextState>(
        find.descendant(of: field, matching: find.byType(EditableText)),
      )
      .textEditingValue
      .selection
      .extentOffset;
  expect(caret(), 13);
  for (final (key, at) in [
    (LogicalKeyboardKey.arrowUp, 7),
    (LogicalKeyboardKey.arrowUp, 3),
    (LogicalKeyboardKey.arrowDown, 7),
  ]) {
    await tester.sendKeyEvent(key);
    await tester.pump();
    expect(tester.takeException(), isNull);
    expect(caret(), at, reason: '${key.keyLabel} in $what');
  }
}

void main() {
  testWidgets('the arrows move through the lines of a message to Moneypenny', (
    tester,
  ) async {
    await atSize(tester, const Size(1400, 900));
    final channel = FakeChannel();
    final board = signedIn(channel);
    addTearDown(board.dispose);
    final chat = MoneypennyChat(
      controller: AssistantController(
        token: 'user-token',
        connect: () => channel,
      ),
    );
    addTearDown(chat.dispose);
    await tester.pumpWidget(
      MaterialApp(
        home: MissionBoardPage(
          board: board,
          desktopWindows: false,
          chat: chat,
          route: const OoRoute(OoPage.overview),
          onRoute: (_) {},
        ),
      ),
    );
    chat.open();
    await tester.pumpAndSettle();
    channel.answer({
      'type': 'ready',
      'conversation': 'c-1',
      'busy': false,
      'entries': <Object>[],
    });
    await tester.pumpAndSettle();
    await arrows(
      tester,
      find.byWidgetPredicate(
        (w) => w is TextField && w.focusNode == chat.composer,
      ),
      'her field',
    );
  });
  testWidgets(
    'the arrows move through the lines of a field where text is selectable',
    (tester) async {
      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: SelectableTextArea(child: TextField(maxLines: 4)),
          ),
        ),
      );
      await arrows(tester, find.byType(TextField), 'selectable area');
    },
  );
}
