// A Run's own window: what is kept of it, when it comes back, and what it is called.
import 'dart:convert';

import 'package:caney/testing.dart' show TestWindowOpening;
import 'package:caney/windows.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/missions_board.dart';
import 'package:outer_office/shell/window_store.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'chat_window_test.dart' show FakeWindows;
import 'states_test.dart' show Gateway, ReadyChannel, signedIn;

MissionBoard _signedOut(Gateway gateway) {
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    pollInterval: null,
    assistantChannel: ReadyChannel.new,
    client: MockClient(gateway.handle),
  );
  addTearDown(board.dispose);
  return board;
}

/// The app as the desktop starts it, over what [store] kept.
Future<(AppWindows, WindowPlaces)> _start(
  WidgetTester tester,
  MissionBoard board,
  LayoutStore store,
) async {
  final places = WindowPlaces(store, rememberOpen: true);
  await places.load();
  await tester.pumpWidget(
    KeyedSubtree(
      key: UniqueKey(),
      child: WindowsHost.wrap(
        OuterOfficeApp(board: board, desktopWindows: true, places: places),
        places: places,
      ),
    ),
  );
  await tester.pump();
  return (AppWindows.of(tester.element(find.byType(OuterOfficeApp))), places);
}

/// Ends the app with its windows open, as closing the main window does.
Future<void> _end(WidgetTester tester) async {
  await tester.pumpWidget(const SizedBox());
  await tester.pump(const Duration(seconds: 1));
}

void main() {
  /// A store that holds the window of the Run on the board, as an app that ended left it.
  Future<MemoryLayoutStore> left(WidgetTester tester) async {
    final store = MemoryLayoutStore();
    final board = await signedIn(Gateway());
    final (windows, _) = await _start(tester, board, store);
    openRunWindow(
      tester.element(find.byType(Scaffold).first),
      board.runs.single,
      board,
    );
    await tester.pump(const Duration(seconds: 1));
    expect(windows.windows, hasLength(1));
    await _end(tester);
    return store;
  }

  setUp(() {
    final opening = TestWindowOpening();
    addTearDown(opening.dispose);
  });

  testWidgets('of an open Run only its IDs are kept', (tester) async {
    final store = await left(tester);
    final open = (jsonDecode(store.kept!) as Map)['open'] as List;
    expect(open, hasLength(1));
    expect((open.single as Map)['args'], {
      'operation': 'operation-alpha',
      'run': 'run-1',
    });
    expect((open.single as Map)['title'], 'Run run-1 | Outer Office');
    expect(store.kept, isNot(contains('user-token')));
    expect(store.kept, isNot(contains('mission-007')));
  });

  testWidgets('it opens again once the person is signed in', (tester) async {
    final store = await left(tester);
    final board = _signedOut(Gateway());
    final (windows, places) = await _start(tester, board, store);
    expect(windows.windows, isEmpty, reason: 'nobody is signed in');
    expect(places.lastOpen, hasLength(1));

    await board.login('operator', 'secret');
    await tester.pump(const Duration(seconds: 1));
    final request = windows.windows.single.request as RunWindowRequest;
    expect(request.run.runId, 'run-1');

    windows.windows.single.close();
    await board.refresh();
    await tester.pump(const Duration(seconds: 1));
    expect(windows.windows, isEmpty, reason: 'once, not at each reading');
    await _end(tester);
  });

  testWidgets('it waits for a reading of the board that worked', (
    tester,
  ) async {
    final store = await left(tester);
    final gateway = Gateway()..boardStatus = 503;
    final board = _signedOut(gateway);
    final (windows, places) = await _start(tester, board, store);
    await board.login('operator', 'secret');
    await tester.pump(const Duration(seconds: 1));
    expect(windows.windows, isEmpty);
    expect(places.lastOpen, hasLength(1), reason: 'not given up');

    gateway.boardStatus = 200;
    await board.refresh();
    await tester.pump(const Duration(seconds: 1));
    expect(windows.windows, hasLength(1));
    await _end(tester);
  });

  testWidgets('a Run the person may not read stays closed and is forgotten', (
    tester,
  ) async {
    final store = await left(tester);
    final board = _signedOut(Gateway()..runs = []);
    final (windows, places) = await _start(tester, board, store);
    await board.login('operator', 'secret');
    await tester.pump(const Duration(seconds: 1));
    expect(windows.windows, isEmpty);
    expect(places.lastOpen, isEmpty);
    await _end(tester);
    expect(store.kept, isNot(contains('run-1')));
  });

  testWidgets('its title loses the Run ID while the access is refused', (
    tester,
  ) async {
    final gateway = Gateway();
    final board = await signedIn(gateway);
    final windows = FakeWindows();
    await tester.pumpWidget(
      AppWindowsScope(
        windows: windows,
        child: OuterOfficeApp(board: board, desktopWindows: true),
      ),
    );
    await tester.pump();
    openRunWindow(
      tester.element(find.byType(Scaffold).first),
      board.runs.single,
      board,
    );
    final window = windows.opened.single;
    expect(window.title, 'Run run-1 | Outer Office');

    gateway.profileStatus = 403;
    await board.refresh();
    expect(window.title, 'Run | Outer Office');

    gateway.profileStatus = 200;
    await board.refresh();
    await tester.pumpAndSettle();
    expect(window.title, 'Run run-1 | Outer Office');
  });

  testWidgets('where no window can open the Run is shown over the page', (
    tester,
  ) async {
    final board = await signedIn(Gateway());
    await tester.pumpWidget(
      AppWindowsScope(
        windows: FakeWindows(refuse_: WindowRefusal.unavailable),
        child: MaterialApp(
          home: Builder(
            builder: (context) => TextButton(
              onPressed: () => openRunWindow(context, board.runs.single, board),
              child: const Text('Open'),
            ),
          ),
        ),
      ),
    );
    await tester.tap(find.text('Open'));
    await tester.pumpAndSettle();
    expect(find.byType(RunWindow), findsOneWidget);
  });

  test('the store keeps one text in the preferences', () async {
    SharedPreferences.setMockInitialValues({});
    const store = WindowStore();
    expect(await store.read(), isNull);
    await store.write('{"open":[]}');
    expect(await store.read(), '{"open":[]}');
  });
}
