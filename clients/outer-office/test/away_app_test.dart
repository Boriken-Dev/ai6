import 'package:caney/notify.dart';
import 'package:caney/windows.dart' show AppWindowList, AppWindowsScope;
import 'package:caney/windows.dart'
    as caney
    show AppWindowHandle, WindowRequest;
import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/assistant_controller.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/notices/away_notices.dart';
import 'package:outer_office/notices/watch_answers.dart';
import 'package:outer_office/settings/oo_config.dart';
import 'package:outer_office/shell/oo_freshness.dart';
import 'package:outer_office/shell/oo_shell.dart';

import 'assistant_test.dart' show FakeChannel;
import 'away_notices_test.dart' show FakeFacts, FakeNotifier;
import 'green_ink_test.dart' show FakeGreenInk, signedIn;

/// The app's windows, whose attention a test moves.
class Attention extends AppWindowList {
  final looked = ValueNotifier(false);

  @override
  ValueListenable<bool> get attended => looked;

  @override
  bool get available => false;

  @override
  caney.AppWindowHandle? open(caney.WindowRequest request) => null;
}

void main() {
  testWidgets('a step that waits for this person is one notice while nobody '
      'looks, its click opens the list, and signing out takes it away', (
    tester,
  ) async {
    final before = ooClock;
    var now = DateTime.fromMillisecondsSinceEpoch(1_798_000_000 * 1000);
    ooClock = () => now;
    addTearDown(() => ooClock = before);
    final notifier = FakeNotifier(leave: NotifyLeave.given);
    final platform = AwayNotices.platformNotifier;
    AwayNotices.platformNotifier = () => notifier;
    addTearDown(() => AwayNotices.platformNotifier = platform);
    tester.view.physicalSize = const Size(1400, 1000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);

    final gateway = FakeGreenInk()..decided = true;
    final board = await signedIn(
      gateway,
      deploymentConfig: OoConfig.parse('[oo.notices]\napprovals = true\n'),
    );
    addTearDown(board.dispose);
    final windows = Attention();
    addTearDown(windows.dispose);
    await tester.pumpWidget(
      AppWindowsScope(
        windows: windows,
        child: OuterOfficeApp(board: board, desktopWindows: false),
      ),
    );
    await tester.pumpAndSettle();
    expect(notifier.history, isEmpty, reason: 'nothing waits yet');
    expect(notifier.asks, 0);

    gateway.decided = false;
    now = now.add(const Duration(minutes: 5));
    await board.refresh();
    await tester.pumpAndSettle();
    expect(notifier.shown.keys, ['approvals:operator-007']);
    expect(
      notifier.shown.values.single.title,
      'A step waits for your approval',
    );
    expect(notifier.shown.values.single.body, isNull);
    expect(
      tester.widget<OoShell>(find.byType(OoShell)).page,
      isNot(OoPage.greenInk),
    );

    notifier.click('approvals:operator-007');
    await tester.pumpAndSettle();
    expect(tester.widget<OoShell>(find.byType(OoShell)).page, OoPage.greenInk);

    notifier.click('approvals:somebody-else');
    expect(notifier.asks, 0);

    windows.looked.value = true;
    await tester.pumpAndSettle();
    expect(notifier.shown, isEmpty, reason: 'a window is looked at again');

    windows.looked.value = false;
    await board.logout();
    await tester.pumpAndSettle();
    expect(notifier.shown, isEmpty);
    notifier.click('approvals:operator-007');
    await tester.pumpAndSettle();
  });

  testWidgets('Moneypenny answering in her real conversation is one notice '
      'while nobody looks, and a click names that conversation', (
    tester,
  ) async {
    final notifier = FakeNotifier(leave: NotifyLeave.given);
    final facts = FakeFacts();
    final looked = ValueNotifier(false);
    final notices = AwayNotices(facts, notifier: () => notifier)
      ..attach(looked);
    addTearDown(notices.dispose);
    final targets = <AwayTarget>[];
    notices.targets.listen(targets.add);
    final channel = FakeChannel();
    final controller = AssistantController(
      token: 'user-token',
      connect: () => channel,
    );
    addTearDown(controller.dispose);
    watchAnswers(notices, controller);
    controller.open();
    channel.answer({
      'type': 'ready',
      'conversation': 'c-1',
      'busy': false,
      'entries': <Object>[],
    });
    await tester.pump();

    channel
      ..answer({'type': 'busy', 'busy': true})
      ..answer({
        'type': 'entry',
        'entry': {
          'role': 'moneypenny',
          'text': 'The private answer.',
          'at': 3.0,
        },
      })
      ..answer({'type': 'busy', 'busy': false});
    await tester.pump();
    await tester.pump();
    expect(notifier.shown.keys, ['answers:person-1']);
    expect(notifier.shown.values.single.title, 'Moneypenny has answered');
    expect(notifier.history.single.body, isNull);
    expect(notifier.history.single.title, isNot(contains('private')));
    notifier.click('answers:person-1');
    expect((targets.single as ConversationTarget).id, 'c-1');

    looked.value = true;
    channel
      ..answer({'type': 'busy', 'busy': true})
      ..answer({
        'type': 'entry',
        'entry': {'role': 'moneypenny', 'text': 'Another.', 'at': 4.0},
      })
      ..answer({'type': 'busy', 'busy': false});
    await tester.pump();
    await tester.pump();
    expect(notifier.history.length, 1, reason: 'she answered where it is seen');
  });

  testWidgets('a person who turned nothing on is never shown or asked '
      'anything', (tester) async {
    final notifier = FakeNotifier(leave: NotifyLeave.notAsked);
    final platform = AwayNotices.platformNotifier;
    AwayNotices.platformNotifier = () => notifier;
    addTearDown(() => AwayNotices.platformNotifier = platform);
    final board = await signedIn(FakeGreenInk());
    addTearDown(board.dispose);
    final windows = Attention();
    addTearDown(windows.dispose);
    await tester.pumpWidget(
      AppWindowsScope(
        windows: windows,
        child: OuterOfficeApp(board: board, desktopWindows: false),
      ),
    );
    await board.refresh();
    await tester.pumpAndSettle();
    expect(board.greenInkRequests, isNotEmpty);
    expect(notifier.history, isEmpty);
    expect(notifier.asks, 0);
  });

  testWidgets('attended is read only by the notices: looking, other tabs and '
      'a locked screen change no part of the sign-in', (tester) async {
    final notifier = FakeNotifier(leave: NotifyLeave.given);
    final platform = AwayNotices.platformNotifier;
    AwayNotices.platformNotifier = () => notifier;
    addTearDown(() => AwayNotices.platformNotifier = platform);
    tester.view.physicalSize = const Size(1400, 1000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final gateway = FakeGreenInk();
    final board = await signedIn(gateway);
    addTearDown(board.dispose);
    final windows = Attention();
    addTearDown(windows.dispose);
    await tester.pumpWidget(
      AppWindowsScope(
        windows: windows,
        child: OuterOfficeApp(board: board, desktopWindows: false),
      ),
    );
    await tester.pumpAndSettle();
    final token = board.accessToken;
    expect(token, isNotNull);
    for (final looked in [true, false, true, false]) {
      windows.looked.value = looked;
      await tester.pumpAndSettle();
      expect(board.accessToken, token);
      expect(board.resuming, isFalse);
    }
  });
}
