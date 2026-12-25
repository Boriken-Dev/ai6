import 'package:flutter/gestures.dart'
    show PointerDeviceKind, PointerScrollEvent;
import 'package:flutter/services.dart' show LogicalKeyboardKey;
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/shell/stay_signed_in.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:outer_office/main.dart' show MissionBoardBoardSignIn;

import 'session_renewal_test.dart' show FakeGateway, close, settle, signedIn;

const _idle = Duration(minutes: 30);
const _before = Duration(minutes: 10);
const _wait = Duration(minutes: 20);

FakeGateway _gateway() => FakeGateway(idle: _idle, cut: false);

/// The chat's own window, which is the only view the person is looking at: its view is wrapped
/// in an [OoActivity] on its own, as `boardThemedApp(around:)` does for it.
Widget _window(void Function() onActivity) => Directionality(
  textDirection: TextDirection.ltr,
  child: OoActivity(
    onActivity: onActivity,
    child: const SizedBox.expand(child: Center(child: Text('window'))),
  ),
);

void main() {
  setUp(() => SharedPreferences.setMockInitialValues({}));

  group('input in a window of its own', () {
    testWidgets(
      'a pointer, a scroll and a key each count, with no focus asked',
      (tester) async {
        var seen = 0;
        await tester.pumpWidget(_window(() => seen++));
        expect(seen, 0, reason: 'nothing is input until something is');

        final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse);
        await mouse.addPointer(location: const Offset(10, 10));
        await mouse.moveTo(const Offset(20, 20));
        expect(seen, greaterThan(0), reason: 'a hover');
        seen = 0;
        await mouse.down(const Offset(20, 20));
        expect(seen, greaterThan(0), reason: 'a press');
        await mouse.up();
        seen = 0;
        await tester.sendEventToBinding(
          PointerScrollEvent(
            position: const Offset(20, 20),
            scrollDelta: const Offset(0, 40),
          ),
        );
        expect(seen, greaterThan(0), reason: 'a scroll');
        seen = 0;
        await tester.sendKeyEvent(LogicalKeyboardKey.keyA);
        expect(seen, greaterThan(0), reason: 'a key');
      },
    );
  });

  group('the sign-in with the chat in a window', () {
    testWidgets('mouse use in the chat\'s window alone keeps it alive, cycle '
        'after cycle', (tester) async {
      final gateway = _gateway();
      final board = await signedIn(tester, gateway);
      // The first renewal is for the input of signing in.
      await tester.pump(_wait + const Duration(seconds: 1));
      await settle(tester);
      expect(gateway.renewals, hasLength(1));

      // From here only her window is used, with the mouse, and the page gets none.
      await tester.pumpWidget(_window(board.markActive));
      final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse);
      await mouse.addPointer(location: const Offset(10, 10));
      for (var cycle = 2; cycle <= 4; cycle++) {
        await mouse.moveTo(Offset(10.0 * cycle, 10));
        await tester.pump(_wait + const Duration(seconds: 1));
        await settle(tester);
        expect(gateway.renewals, hasLength(cycle), reason: 'cycle $cycle');
        expect(board.idleEnds, isNull, reason: 'no question while it is used');
      }
      expect(board.accessToken, 'token-1');
      await close(tester, board);
    });

    testWidgets('no use of either window ends it, after the question', (
      tester,
    ) async {
      final gateway = _gateway();
      final board = await signedIn(tester, gateway);
      await tester.pump(_wait + const Duration(seconds: 1));
      await settle(tester);
      expect(gateway.renewals, hasLength(1));

      await tester.pumpWidget(_window(board.markActive));
      await tester.pump(_wait + const Duration(seconds: 1));
      await settle(tester);
      expect(gateway.renewals, hasLength(1), reason: 'nothing to renew for');
      expect(board.idleEnds, isNotNull, reason: 'the question is asked');
      await tester.pump(_before + const Duration(seconds: 1));
      await settle(tester);
      expect(board.accessToken, isNull, reason: 'signed out');
      await close(tester, board);
    });
  });

  group('the app\'s focus, as caney reports it with two windows', () {
    testWidgets('losing the focus keeps the board visible; hidden stops it, '
        'resuming brings it back', (tester) async {
      final gateway = _gateway();
      final board = await signedIn(tester, gateway);
      final binding = tester.binding;
      expect(board.visible, isTrue);
      // The whole app lost the focus: still shown, still polling.
      binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
      expect(board.visible, isTrue);
      binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
      expect(board.visible, isFalse);
      binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
      expect(board.visible, isTrue, reason: 'shown again, not yet focused');
      binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      expect(board.visible, isTrue);
      await close(tester, board);
    });
  });
}
