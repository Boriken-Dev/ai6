import 'package:caney/shell.dart'
    show PanelSlot, ShellFrame, ToolButton, ToolMenu;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/chat_layout.dart';
import 'package:outer_office/assistant/chat_region.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/oo_shell.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'chat_settings_fixture.dart';
import 'polish_test.dart' show FakeChannel, atSize, signedIn;

/// Moneypenny's panel in the frame's look: the frame draws her bar (title, menu, work area,
/// close), her floating chat and her window draw one of caney's tool buttons and menu, and a
/// record of `[oo.chat]` stored before is read as it was.
void main() {
  setUp(() => SharedPreferences.setMockInitialValues({}));

  Future<MoneypennyChat> open(
    WidgetTester tester,
    Map<String, Object?> chat, {
    Size size = const Size(1400, 900),
  }) async {
    await atSize(tester, size);
    final fixture = ChatSettingsFixture({
      'ana': {'chat': chat},
    });
    final board = signedIn(FakeChannel(), chatPreferences: fixture.preferences);
    addTearDown(board.dispose);
    await tester.pumpWidget(
      OuterOfficeApp(board: board, desktopWindows: false),
    );
    await tester.pumpAndSettle();
    return tester.widget<MissionBoardPage>(find.byType(MissionBoardPage)).chat!;
  }

  final ownBar = find.descendant(
    of: find.byType(ChatPanel),
    matching: find.byType(ToolMenu),
  );

  testWidgets('docked: the frame draws her bar, and the chat draws none of '
      'its own', (tester) async {
    await open(tester, {'layout': 'docked', 'width': 400});
    expect(find.byType(ChatPanel), findsOneWidget);
    expect(ownBar, findsNothing, reason: 'no second menu in the chat');
    expect(
      find.descendant(
        of: find.byType(ChatPanel),
        matching: find.byType(ToolButton),
      ),
      findsNothing,
    );
    // The frame's bar: her name, one menu, Expand and Hide.
    expect(find.byTooltip('Moneypenny menu'), findsOneWidget);
    expect(find.byTooltip('Expand (Ctrl+Alt+Shift+I)'), findsOneWidget);
    // The top bar's button of hers says the same: the bar's and that one.
    expect(find.byTooltip('Hide Moneypenny (Ctrl+Alt+I)'), findsWidgets);
    await tester.tap(find.byTooltip('Moneypenny menu'));
    await tester.pumpAndSettle();
    for (final entry in [
      'Dock on the left',
      'Float over the page',
      'New conversation',
      'Export conversation',
    ]) {
      expect(find.text(entry), findsOneWidget, reason: entry);
    }
  });

  testWidgets(
    'expanded: the frame\'s Back to the side gives the area back, and '
    'the chat has no chip of its own for it',
    (tester) async {
      final chat = await open(tester, {'layout': 'expanded', 'width': 400});
      expect(find.byType(ActionChip), findsNothing);
      expect(
        ShellFrame.of(tester.element(find.byType(ChatPanel))).focus.name,
        'right',
      );
      await tester.tap(find.byTooltip('Back to the side (Ctrl+Alt+Shift+I)'));
      await tester.pumpAndSettle();
      expect(chat.layout, ChatLayout.docked);
    },
  );

  testWidgets('floating: her own bar is caney\'s tool buttons and menu', (
    tester,
  ) async {
    await open(tester, {'layout': 'floating', 'width': 400});
    expect(ownBar, findsOneWidget);
    expect(find.byTooltip('Moneypenny menu'), findsOneWidget);
    expect(find.textContaining('Hide Moneypenny'), findsNothing);
    expect(find.byTooltip('Hide Moneypenny (Ctrl+Alt+I)'), findsWidgets);
  });

  testWidgets('her window: a bar of her own with Bring back', (tester) async {
    final chat = await open(tester, {'layout': 'docked', 'width': 400});
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ChatPanel(
            chat: chat,
            placement: ChatPlacement.side,
            inWindow: true,
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(ownBar, findsOneWidget);
    expect(find.byTooltip('Bring back (Ctrl+Alt+O)'), findsWidgets);
  });

  group('a layout stored before is read as it was', () {
    testWidgets('docked on the left at 420', (tester) async {
      final chat = await open(tester, {
        'layout': 'docked',
        'width': 420,
        'side': 'left',
      });
      expect(chat.side, ChatSide.left);
      expect(tester.getSize(find.byType(ChatPanel)).width, 420);
      expect(tester.getRect(find.byType(ChatPanel)).left, lessThan(700));
      final layout = tester.widget<OoShell>(find.byType(OoShell)).layout;
      expect(layout.panelOpen(PanelSlot.right), isTrue);
      expect(layout.panelSize(PanelSlot.right), 420);
    });

    testWidgets('floating at its place', (tester) async {
      await open(tester, {
        'layout': 'floating',
        'width': 400,
        'float_left': 100.0,
        'float_top': 80.0,
        'float_width': 380.0,
        'float_height': 500.0,
      });
      final rect = tester.getRect(find.byType(ChatPanel));
      expect(rect.width, 380);
      expect(
        rect.height,
        inInclusiveRange(440, 500),
        reason: 'inside its edges',
      );
    });

    testWidgets('collapsed stays hidden and keeps its width', (tester) async {
      final chat = await open(tester, {'layout': 'collapsed', 'width': 560});
      expect(find.byType(ChatPanel), findsNothing);
      expect(chat.width, 560);
    });
  });
}
