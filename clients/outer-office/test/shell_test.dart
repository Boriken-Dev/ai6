import 'dart:ui' show SemanticsAction, Size;

import 'package:caney/shell.dart' show CommandPalette, SectionRail;
import 'package:flutter/semantics.dart' show SemanticsNode;

import 'tab_finders.dart';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart' show Drawer, ListTile, ValueKey;
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/run_detail.dart' show RunDetail;
import 'package:outer_office/widgets/oo_data_table.dart';
import 'package:outer_office/shell/oo_shell.dart';
import 'package:outer_office/theme/oo_backdrop.dart';
import 'package:outer_office/theme/oo_decor.dart';

import 'shell_navigation.dart';

const railPages = [
  'Overview',
  'Operations',
  'Missions',
  'Runs',
  'Agents',
  'Stations',
  'Green Ink',
  'Briefings',
  'Reports',
  'Sandboxes',
  'Secrets',
  'Theaters',
  'System settings',
  'Loadouts',
  'Overlays',
  'MCP Servers',
  'Account Pools',
  'Timeline',
  'Audit',
];

Future<MissionBoard> demoAt(WidgetTester tester, Size size) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  final board = MissionBoard(
    apiOrigin: Uri.parse('https://oo.example'),
    demo: true,
    pollInterval: null,
  );
  addTearDown(board.dispose);
  await tester.pumpWidget(OuterOfficeApp(board: board, desktopWindows: false));
  await tester.pumpAndSettle();
  return board;
}

void main() {
  testWidgets('a fresh start opens Overview, which lists held briefs', (
    tester,
  ) async {
    await demoAt(tester, const Size(1400, 1550));
    expect(find.text('Command overview'), findsOneWidget);
    // The held brief is one row of Upcoming, not also a line of the attention list.
    expect(find.text('Resolve github item org/repo#7'), findsOneWidget);
    expect(
      find.text(
        'Brief "Resolve github item org/repo#7" is held for review in '
        'Operation G',
      ),
      findsNothing,
    );
    await tester.ensureVisible(find.text('Review'));
    await tester.tap(find.text('Review'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Held briefs'));
    await tester.pumpAndSettle();
    expect(find.text('Resolve github item org/repo#7'), findsOneWidget);
  });

  for (final size in [const Size(1400, 1550), const Size(1000, 1550)]) {
    testWidgets(
      'a screen reader hears each button of the top bar and each page '
      'of the rail, and opens the search, at ${size.width} px',
      (tester) async {
        final semantics = tester.ensureSemantics();
        await demoAt(tester, size);
        SemanticsNode root() => tester
            .binding
            .renderViews
            .first
            .owner!
            .semanticsOwner!
            .rootSemanticsNode!;
        final buttons = <String, SemanticsNode>{};
        final tips = <String>[];
        void read(SemanticsNode node) {
          final data = node.getSemanticsData();
          if (data.tooltip.isNotEmpty) tips.add(data.tooltip);
          if (data.flagsCollection.isButton &&
              data.hasAction(SemanticsAction.tap)) {
            final name = data.label.isEmpty ? data.tooltip : data.label;
            // A section with something waiting says how many after its name.
            buttons.putIfAbsent(
              name.split('\n').first.replaceFirst(RegExp(r', \d+ new$'), ''),
              () => node,
            );
          }
          node.visitChildren((child) {
            read(child);
            return true;
          });
        }

        read(root());
        final search = size.width < 1200 ? 'Open command palette' : 'Search';
        expect(
          buttons.keys,
          containsAll([search, 'Copy link to this page', ...railPages]),
        );
        expect(
          tips.any(
            (name) =>
                name.startsWith('Needs a person') ||
                name.startsWith('Worth a look') ||
                name.startsWith('Nothing needs a person'),
          ),
          isTrue,
        );
        expect(
          buttons.keys,
          isNot(contains('')),
          reason: 'a button with no name',
        );
        final open = buttons[search]!;
        expect(
          open.getSemanticsData().hasAction(SemanticsAction.focus),
          isTrue,
          reason: 'a screen reader follows the focus to it',
        );
        open.owner!.performAction(open.id, SemanticsAction.tap);
        await tester.pumpAndSettle();
        expect(find.byType(CommandPalette), findsOneWidget);
        semantics.dispose();
      },
    );
  }

  testWidgets('a wide window has the labelled rail', (tester) async {
    await demoAt(tester, const Size(1400, 1550));
    expect(
      tester.widget<SectionRail>(find.byType(SectionRail)).labelled,
      isTrue,
    );
    expect(tester.getSize(find.byType(SectionRail)).width, 226);
    for (final page in railPages) {
      expect(navLabel(page), findsOneWidget, reason: page);
    }
    expect(find.byTooltip('Open navigation menu'), findsNothing);
  });

  testWidgets('a middle-width window has the icon rail, labels on hover', (
    tester,
  ) async {
    await demoAt(tester, const Size(1000, 1600));
    final rail = tester.widget<SectionRail>(find.byType(SectionRail));
    expect(rail.labelled, isFalse);
    expect(rail.sections, hasLength(22));
    expect(tester.getSize(find.byType(SectionRail)).width, ooIconRailWidth);
    for (final page in railPages) {
      expect(navLabel(page), findsOneWidget, reason: page);
    }
    await openPage(tester, 'Audit');
    expect(find.text('operator-007'), findsOneWidget);
    expect(find.text('Mission create requested'), findsOneWidget);
  });

  testWidgets('a narrow window puts the rail behind a menu button', (
    tester,
  ) async {
    await demoAt(tester, const Size(800, 1600));
    expect(find.byType(SectionRail), findsNothing);
    expect(find.byTooltip('Open navigation menu'), findsOneWidget);
    await tester.tap(find.byTooltip('Open navigation menu'));
    await tester.pumpAndSettle();
    expect(
      find.descendant(
        of: find.byType(Drawer),
        matching: find.byType(SectionRail),
      ),
      findsOneWidget,
    );
    expect(
      tester.widget<SectionRail>(find.byType(SectionRail)).sections,
      hasLength(22),
    );
    await tester.tap(navLabel('Runs'));
    await tester.pumpAndSettle();
    expect(find.byType(Drawer), findsNothing);
    // Runs open in groups, by what needs a person.
    expect(find.text('Going on'), findsOneWidget);
  });

  testWidgets('Overview counts what the board holds and links what needs '
      'attention', (tester) async {
    await demoAt(tester, const Size(1400, 1550));
    await openPage(tester, 'Overview');
    expect(find.text('Command overview'), findsOneWidget);
    // The theme's map is Overview's background; the wallpaper is only for empty pages.
    expect(find.byType(OoMapBackground), findsOneWidget);
    expect(find.byType(OoBackdrop), findsNothing);
    expect(find.text('2 online · 0 dark'), findsNothing);
    expect(find.text('1 online · 1 dark'), findsOneWidget);
    expect(find.text('of 9 Runs'), findsOneWidget);
    // A dark Station is shown once, in the Stations list under its tile, not again as an
    // attention item.
    expect(find.text('Station station-remote-02 has gone dark'), findsNothing);
    expect(find.text('station-remote-02'), findsOneWidget);
    expect(find.text('dark'), findsOneWidget);
    // The past refusal is listed too, muted and labelled, with its own Station link.
    expect(find.text('Historical, no longer current'), findsOneWidget);
    expect(find.text('PAST CONDITIONS'), findsOneWidget);
    await tester.ensureVisible(find.text('station-remote-02'));
    await tester.tap(find.text('station-remote-02'));
    await tester.pumpAndSettle();
    expect(
      find.descendant(
        of: find.byKey(const ValueKey('hub-id')),
        matching: find.text('station-remote-02'),
      ),
      findsOneWidget,
    );
  });

  testWidgets('Operations counts each Operation\'s Missions by state', (
    tester,
  ) async {
    await demoAt(tester, const Size(1400, 1550));
    await openPage(tester, 'Operations');
    expect(find.text('Operation harbor'), findsOneWidget);
    expect(find.text('4 Missions'), findsOneWidget);
    // harbor's one, and atlas's one.
    expect(find.text('working 1'), findsNWidgets(2));
  });

  testWidgets('Runs sort by state or update time and open without a '
      'wallpaper', (tester) async {
    OoTablePreferences.runsAsTable.value = true;
    addTearDown(() => OoTablePreferences.runsAsTable.value = false);
    final board = await demoAt(tester, const Size(1400, 1550));
    board.runs = [
      for (final (run, at) in [
        (board.runs[0], 300.0),
        (board.runs[1], 100.0),
        (board.runs[2], 200.0),
      ])
        RunSummary(
          operationId: run.operationId,
          missionId: run.missionId,
          runId: run.runId,
          state: run.state,
          sequence: run.sequence,
          updatedAt: at,
          stationId: run.stationId,
          agent: run.agent,
        ),
    ];
    await openPage(tester, 'Runs');
    expectNoBackdrop(find.byType(OoDataTable<RunSummary>));
    expect(find.byType(OoBackdrop), findsNothing);
    List<String> order() =>
        [
          for (final run in [
            'preview-run-007',
            'preview-run-008',
            'preview-run-021',
          ])
            run,
        ]..sort(
          (a, b) => tester
              .getTopLeft(find.byTooltip(a))
              .dy
              .compareTo(tester.getTopLeft(find.byTooltip(b)).dy),
        );
    // By Operation's name: atlas, then harbor.
    expect(order(), ['preview-run-008', 'preview-run-007', 'preview-run-021']);
    await tester.tap(find.text('Updated'));
    await tester.pumpAndSettle();
    expect(order(), ['preview-run-008', 'preview-run-021', 'preview-run-007']);
    expect(find.text('Sorted by: updated'), findsOneWidget);
    await tester.tap(find.text('Updated'));
    await tester.pumpAndSettle();
    expect(order().first, 'preview-run-007');
    await tester.tap(find.text('State'));
    await tester.pumpAndSettle();
    expect(order(), ['preview-run-007', 'preview-run-008', 'preview-run-021']);
    // Every column sorts through the route.
    await tester.tap(find.text('Run'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Run'));
    await tester.pumpAndSettle();
    expect(find.text('Sorted by: run'), findsOneWidget);
    expect(order(), ['preview-run-021', 'preview-run-008', 'preview-run-007']);
    await tester.tap(find.text('Operation'));
    await tester.pumpAndSettle();
    expect(order().first, 'preview-run-008', reason: 'atlas before harbor');

    await tester.tap(find.byTooltip('preview-run-008'));
    await tester.pumpAndSettle();
    expectNoBackdrop(find.byType(RunDetail));
  });

  testWidgets('Theaters are a tab of Stations', (tester) async {
    await demoAt(tester, const Size(1400, 1550));
    await openPage(tester, 'Stations');
    await openStationHub(tester, 'station-control-01');
    await tester.tap(tabOf('Theaters'));
    await tester.pumpAndSettle();
    // The Theaters tab lists them as rows; the Station's card beside it has them as chips.
    expect(
      find.descendant(
        of: find.byType(ListTile),
        matching: find.text('Theater build-box'),
      ),
      findsOneWidget,
    );
    expect(find.textContaining('Station station-control-01'), findsWidgets);
  });
}
