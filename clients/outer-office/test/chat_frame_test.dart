import 'dart:async';

import 'package:caney/shell.dart' show PanelSlot, ShellFrame;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/assistant_controller.dart';
import 'package:outer_office/assistant/assistant_panel.dart'
    show MoneypennyAvatar;
import 'package:outer_office/assistant/chat_layout.dart';
import 'package:outer_office/assistant/chat_region.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/settings/oo_config.dart';
import 'package:outer_office/shell/oo_shell.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'chat_settings_fixture.dart';
import 'polish_test.dart' show FakeChannel, atSize, signedIn;

/// Records that arrive when the test lets them, as `[oo.chat]` does after sign-in.
class _LateRecords extends ChatPreferences {
  _LateRecords(this.records)
    : super(
        (person) =>
            OoConfig.fromDocument({'oo': records[person] ?? const {}}).chat,
        (person, changes) async {},
      );

  final Map<String, Map<String, Object?>> records;
  final _arrival = <String, Completer<void>>{};

  @override
  Future<ChatPlace?> read(String personId) async {
    await _arrival.putIfAbsent(personId, Completer<void>.new).future;
    return super.read(personId);
  }

  @override
  Future<bool> readFollow(String personId) async => false;

  void arrive(String person) =>
      _arrival.putIfAbsent(person, Completer<void>.new).complete();
}

void main() {
  setUp(() => SharedPreferences.setMockInitialValues({}));

  MoneypennyChat chatOver(ChatPreferences preferences) {
    final chat = MoneypennyChat(
      controller: AssistantController(token: 't', connect: FakeChannel.new),
      preferences: preferences,
    );
    addTearDown(chat.dispose);
    return chat;
  }

  group('the record that arrives after sign-in', () {
    test('does not replace what the person chose meanwhile', () async {
      final late = _LateRecords({
        'ana': {
          'chat': {'layout': 'docked', 'width': 400, 'side': 'left'},
        },
      });
      final chat = chatOver(late);
      final restored = chat.restore('ana', narrow: false);
      // Before it arrives she widens the chat and docks it on the right.
      chat.resize(520);
      chat.dock(to: ChatSide.right);
      late.arrive('ana');
      await restored;
      expect(chat.width, 520);
      expect(chat.side, ChatSide.right);
      expect(chat.layout, ChatLayout.docked, reason: 'docking is a change too');
    });

    test('is what the person has when they changed nothing', () async {
      final late = _LateRecords({
        'ana': {
          'chat': {'layout': 'docked', 'width': 400, 'side': 'left'},
        },
      });
      final chat = chatOver(late);
      final restored = chat.restore('ana', narrow: false);
      late.arrive('ana');
      await restored;
      expect(chat.width, 400);
      expect(chat.side, ChatSide.left);
      expect(chat.layout, ChatLayout.docked);
    });

    test(
      'of somebody else does not take over the first person\'s choices',
      () async {
        final late = _LateRecords({
          'ana': {
            'chat': {'layout': 'docked', 'width': 400},
          },
          'ben': {
            'chat': {'layout': 'collapsed', 'width': 560, 'side': 'left'},
          },
        });
        final chat = chatOver(late);
        final first = chat.restore('ana', narrow: false);
        late.arrive('ana');
        await first;
        chat.resize(480);
        final second = chat.restore('ben', narrow: false);
        late.arrive('ben');
        await second;
        expect(chat.width, 560, reason: 'ben\'s own, not ana\'s 480');
        expect(chat.side, ChatSide.left);
        expect(chat.layout, ChatLayout.collapsed);
      },
    );
  });

  group('the frame holds her panel', () {
    testWidgets('built only while it is open: a closed chat keeps nothing '
        'a prompt in it could show', (tester) async {
      await atSize(tester, const Size(1400, 900));
      final channel = FakeChannel();
      final board = signedIn(channel);
      addTearDown(board.dispose);
      await tester.pumpWidget(
        OuterOfficeApp(board: board, desktopWindows: false),
      );
      await tester.pumpAndSettle();
      final chat = tester
          .widget<MissionBoardPage>(find.byType(MissionBoardPage))
          .chat!;
      chat.open();
      await tester.pumpAndSettle();
      channel.answer({
        'type': 'ready',
        'conversation': 'c-1',
        'entries': [
          {'role': 'moneypenny', 'text': 'one-time code 424242', 'at': 1.0},
        ],
      });
      await tester.pumpAndSettle();
      expect(
        find.text('one-time code 424242', findRichText: true),
        findsOneWidget,
      );

      chat.collapse();
      await tester.pumpAndSettle();
      expect(
        find.byType(ChatPanel, skipOffstage: false),
        findsNothing,
        reason: 'not kept built',
      );
      expect(
        find.text(
          'one-time code 424242',
          findRichText: true,
          skipOffstage: false,
        ),
        findsNothing,
        reason: 'not readable',
      );
    });

    testWidgets(
      'the bar is hers: her portrait, her name in the display face and '
      'the keys in the tooltips of its buttons',
      (tester) async {
        await atSize(tester, const Size(1400, 900));
        final board = signedIn(FakeChannel());
        addTearDown(board.dispose);
        await tester.pumpWidget(
          OuterOfficeApp(board: board, desktopWindows: false),
        );
        await tester.pumpAndSettle();
        tester
            .widget<MissionBoardPage>(find.byType(MissionBoardPage))
            .chat!
            .open();
        await tester.pumpAndSettle();
        final bar = find.byType(ChatPanel);
        expect(bar, findsOneWidget);
        expect(find.byType(MoneypennyAvatar), findsOneWidget);
        final name = tester.widget<Text>(
          find
              .descendant(
                of: find.byType(ShellFrame),
                matching: find.text('Moneypenny'),
              )
              .first,
        );
        expect(name.style?.fontFamily, 'Cinzel');
        final tooltips = [
          for (final tip in tester.widgetList<Tooltip>(find.byType(Tooltip)))
            tip.message ?? '',
        ];
        expect(
          tooltips.any((message) => message.contains('Ctrl+Alt+Shift+I')),
          isTrue,
          reason: 'the fill button names its keys: $tooltips',
        );
      },
    );

    testWidgets('mirrors the chat, which stays the one record: no store of '
        'its own, and another person does not inherit her layout', (
      tester,
    ) async {
      final fixture = ChatSettingsFixture({
        'ana': {
          'chat': {'layout': 'docked', 'width': 400},
        },
        'ben': {
          'chat': {'layout': 'collapsed', 'width': 560},
        },
      });
      await atSize(tester, const Size(1400, 900));
      final anaChannel = FakeChannel();
      final ana = signedIn(anaChannel, chatPreferences: fixture.preferences);
      addTearDown(ana.dispose);
      await tester.pumpWidget(
        OuterOfficeApp(board: ana, desktopWindows: false),
      );
      await tester.pumpAndSettle();
      expect(tester.getSize(find.byType(ChatPanel)).width, 400);
      final layout = tester.widget<OoShell>(find.byType(OoShell)).layout;
      expect(layout.panelOpen(PanelSlot.right), isTrue);
      expect(layout.panelSize(PanelSlot.right), 400);

      // Somebody else signs in: the frame starts from his record, not from hers.
      final benChannel = FakeChannel();
      final ben = signedIn(benChannel, chatPreferences: fixture.preferences)
        ..userSession = const UserSessionSummary(
          personId: 'ben',
          moneypenny: true,
          name: 'ben',
          displayName: 'Ben Lee',
          groups: [],
          expiresAt: 1_900_000_000,
          operations: [],
        );
      addTearDown(ben.dispose);
      await tester.pumpWidget(
        OuterOfficeApp(board: ben, desktopWindows: false),
      );
      await tester.pumpAndSettle();
      expect(find.byType(ChatPanel), findsNothing, reason: 'his is collapsed');
      final after = tester.widget<OoShell>(find.byType(OoShell)).layout;
      expect(after.panelOpen(PanelSlot.right), isFalse);
      expect(after.panelSize(PanelSlot.right), 560);
      expect(find.byType(ShellFrame), findsOneWidget);
    });

    testWidgets('a width one person dragged is not the next one\'s on the same '
        'page: he gets the first width', (tester) async {
      final fixture = ChatSettingsFixture({
        'ana': {
          'chat': {'layout': 'docked', 'width': 400},
        },
        'ben': {
          'chat': {'layout': 'docked', 'width': 400},
        },
      });
      await atSize(tester, const Size(1400, 900));
      final ana = signedIn(FakeChannel(), chatPreferences: fixture.preferences);
      addTearDown(ana.dispose);
      await tester.pumpWidget(
        OuterOfficeApp(board: ana, desktopWindows: false),
      );
      await tester.pumpAndSettle();
      expect(tester.getSize(find.byType(ChatPanel)).width, 400);

      // Ana drags the divider wider and lets go.
      final handle = find.byWidgetPredicate(
        (widget) =>
            widget is Semantics &&
            widget.properties.label == 'Resize Moneypenny',
      );
      await tester.drag(handle, const Offset(-100, 0));
      await tester.pumpAndSettle();
      expect(tester.getSize(find.byType(ChatPanel)).width, 500);

      // Ben signs in on the same page: his record says 400, and the panel is 400 wide.
      final ben = signedIn(FakeChannel(), chatPreferences: fixture.preferences)
        ..userSession = const UserSessionSummary(
          personId: 'ben',
          moneypenny: true,
          name: 'ben',
          displayName: 'Ben Lee',
          groups: [],
          expiresAt: 1_900_000_000,
          operations: [],
        );
      addTearDown(ben.dispose);
      await tester.pumpWidget(
        OuterOfficeApp(board: ben, desktopWindows: false),
      );
      await tester.pumpAndSettle();
      expect(
        tester.getSize(find.byType(ChatPanel)).width,
        400,
        reason: 'what Ana dragged is not his',
      );
      final layout = tester.widget<OoShell>(find.byType(OoShell)).layout;
      expect(layout.panelSize(PanelSlot.right), 400);
    });
  });
}
