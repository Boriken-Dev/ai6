import 'package:caney/shell.dart' show ShellFrame, ShellLayout;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/attention_counts.dart';
import 'package:outer_office/shell/attention_summary.dart';
import 'package:outer_office/shell/oo_shell.dart';
import 'package:outer_office/theme/oo_theme.dart';

import 'attention_fake.dart';

AttentionSummary _summary(List<Map<String, Object?>> items) =>
    AttentionSummary.fromJson(attentionBody(items: items));

Map<String, Object?> _item(String id, String page, {String? condition}) =>
    attentionEntry(
      id: id,
      kind: 'report',
      title: id,
      route: {'page': page},
      condition: condition ?? 'current',
    );

/// What waits for a person in a section is what the attention summary says is theirs to look at
/// there: the bell's items, by the page each names.
void main() {
  test('a section counts the open items that name it, and no others', () {
    final summary = _summary([
      _item('a', 'reports'),
      _item('b', 'reports'),
      _item('c', 'reports', condition: 'unverified'),
      _item('d', 'reports', condition: 'historical'),
      _item('e', 'stations'),
    ]);
    expect(attentionCountOf(summary, OoPage.reports), 3);
    expect(attentionCountOf(summary, OoPage.stations), 1);
    expect(attentionCountOf(summary, OoPage.audit), 0);
    expect(attentionCountOf(null, OoPage.reports), 0);
  });

  test(
    'Green Ink counts what waits for a person, not every pending request',
    () {
      final summary = _summary([
        attentionEntry(
          id: 'ask',
          kind: 'green_ink',
          title: 'ask',
          route: {'page': 'green_ink'},
        ),
        attentionEntry(
          id: 'look',
          kind: 'green_ink',
          title: 'look',
          route: {'page': 'green_ink'},
          attention: 'worth_a_look',
        ),
      ]);
      expect(attentionCountOf(summary, OoPage.greenInk), 1);
    },
  );

  for (final signs in [true, false]) {
    testWidgets(
      'a phone bar has ${signs ? 'Green Ink and Charges under More' : 'Charges, '
                'for a person who may not sign anywhere'}',
      (tester) async {
        final layout = ShellLayout();
        addTearDown(layout.dispose);
        tester.view.physicalSize = const Size(390, 844);
        tester.view.devicePixelRatio = 1;
        addTearDown(tester.view.reset);
        await tester.pumpWidget(
          MaterialApp(
            theme: ooTheme(OoThemeId.classic),
            home: OoShell(
              pages: [
                for (final group in OoRailGroup.values)
                  for (final page in group.pages)
                    if (signs || page != OoPage.greenInk) page,
              ],
              page: OoPage.overview,
              onSelect: (_) {},
              layout: layout,
              main: (context, page) => const SizedBox(),
            ),
          ),
        );
        await tester.pumpAndSettle();
        final bar = find.byKey(ShellFrame.phoneBarKey);
        Finder inBar(String label) =>
            find.descendant(of: bar, matching: find.text(label));
        expect(inBar('Green Ink'), signs ? findsOneWidget : findsNothing);
        expect(inBar('Charges'), signs ? findsNothing : findsOneWidget);
      },
    );
  }

  testWidgets('More on a phone counts what waits in the sections under it', (
    tester,
  ) async {
    final board = MissionBoard(
      apiOrigin: Uri.parse('https://oo.example'),
      pollInterval: null,
    );
    addTearDown(board.dispose);
    final layout = ShellLayout();
    addTearDown(layout.dispose);
    board.attention = _summary([
      _item('a', 'reports'),
      _item('b', 'reports'),
      _item('c', 'stations'),
      _item('d', 'overview'),
    ]);
    tester.view.physicalSize = const Size(390, 844);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final handle = tester.ensureSemantics();
    await tester.pumpWidget(
      MaterialApp(
        theme: ooTheme(OoThemeId.classic),
        home: OoShell(
          pages: [for (final group in OoRailGroup.values) ...group.pages],
          page: OoPage.overview,
          onSelect: (_) {},
          layout: layout,
          counts: (page) => attentionCount(board, () => board.attention, page),
          main: (context, page) => const SizedBox(),
        ),
      ),
    );
    await tester.pumpAndSettle();
    final bar = find.byKey(ShellFrame.phoneBarKey);
    String moreSays() => tester
        .getSemantics(find.descendant(of: bar, matching: find.text('More')))
        .label;
    // Overview is in the bar; Reports and Stations are under More.
    expect(moreSays(), 'More, 3 new');
    board.attention = _summary([_item('a', 'overview')]);
    board.notifyListeners();
    await tester.pump();
    expect(moreSays(), 'More');
    handle.dispose();
  });
}
