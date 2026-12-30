import 'package:caney/testing.dart'
    show PageAddress, addressRouteInformationProvider;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/routes/page_route_provider.dart';
import 'package:outer_office/shell/oo_shell.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'shell_navigation.dart';
import 'work_views_test.dart' show demoBoard;

/// A browser's address and history, as the page sees them.
class FakeBar implements PageAddress {
  FakeBar(String route) : entries = [route], states = [null];

  final List<String> entries;
  final List<Object?> states;
  int at = 0;
  VoidCallback? _changed;

  @override
  String get route => entries[at];

  @override
  Object? get state => states[at];

  @override
  void push(Object? state, String route) {
    entries.removeRange(at + 1, entries.length);
    states.removeRange(at + 1, states.length);
    entries.add(route);
    states.add(state);
    at++;
  }

  @override
  void replace(Object? state, String route) {
    entries[at] = route;
    states[at] = state;
  }

  @override
  VoidCallback listen(VoidCallback popped) {
    _changed = popped;
    return () => _changed = null;
  }

  @override
  int get length => entries.length;

  /// None, as in a browser with no Navigation API.
  @override
  List<String>? get keys => null;

  @override
  void go(int steps, {String? key}) {
    at += steps;
    _changed!();
  }

  void type(String route) {
    push(null, route);
    _changed!();
  }
}

/// Makes [bar] the page's own, as in a browser whose windows are views, until the test ends.
void keepAddress(PageAddress bar) {
  final before = makeRouteProvider;
  makeRouteProvider = () => addressRouteInformationProvider(bar);
  addTearDown(() => makeRouteProvider = before);
}

void main() {
  setUp(() => SharedPreferences.setMockInitialValues({}));

  testWidgets('where the app keeps the address: it opens on it, writes each '
      'page, and follows back, forward and a typed one', (tester) async {
    tester.view.physicalSize = const Size(1400, 1550);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final bar = FakeBar('/audit');
    keepAddress(bar);
    final board = demoBoard();
    await tester.pumpWidget(
      OuterOfficeApp(board: board, desktopWindows: false),
    );
    await tester.pumpAndSettle();
    OoPage shown() => tester.widget<OoShell>(find.byType(OoShell)).page;
    expect(shown(), OoPage.audit);
    expect(bar.entries, ['/audit']);

    await openPage(tester, 'Missions');
    await openPage(tester, 'Agents');
    expect(bar.entries, ['/audit', '/missions', '/agents']);

    bar.go(-1);
    await tester.pumpAndSettle();
    expect(shown(), OoPage.missions);
    bar.go(-1);
    await tester.pumpAndSettle();
    expect(shown(), OoPage.audit);
    bar.go(2);
    await tester.pumpAndSettle();
    expect(shown(), OoPage.agents);
    expect(bar.entries, [
      '/audit',
      '/missions',
      '/agents',
    ], reason: 'going back and forward adds nothing');

    bar.type('/stations');
    await tester.pumpAndSettle();
    expect(shown(), OoPage.stations);
    expect(bar.entries, ['/audit', '/missions', '/agents', '/stations']);

    await tester.pumpWidget(const SizedBox());
    expect(bar._changed, isNull, reason: 'it stops listening');
  });

  testWidgets('back closes a dialog of the page left, and the secret in it', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(1400, 1550);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final semantics = tester.ensureSemantics();
    final bar = FakeBar('/missions');
    keepAddress(bar);
    await tester.pumpWidget(
      OuterOfficeApp(board: demoBoard(), desktopWindows: false),
    );
    await tester.pumpAndSettle();
    await openPage(tester, 'Agents');
    final answer = showDialog<String>(
      context: tester.element(find.byType(OoShell)),
      barrierDismissible: false,
      builder: (_) => const AlertDialog(content: SelectableText('hunter2')),
    );
    await tester.pumpAndSettle();
    expect(find.text('hunter2'), findsOneWidget);

    bar.go(-1);
    await tester.pumpAndSettle();
    expect(tester.widget<OoShell>(find.byType(OoShell)).page, OoPage.missions);
    expectForgotten(tester, 'hunter2');
    expect(await answer, isNull);
    semantics.dispose();
  });
}
