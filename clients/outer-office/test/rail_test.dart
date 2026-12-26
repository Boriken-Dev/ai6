import 'package:caney/shell.dart' show SectionRail, ShellForm, ShellFrame;
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/widgets/oo_entity_hub.dart' show OoEntityHeader;
import 'package:outer_office/main.dart';
import 'package:outer_office/settings/oo_config.dart';
import 'package:outer_office/shell/oo_shell.dart';
import 'package:outer_office/shell/top_bar.dart';

import 'shell_navigation.dart' show expectBarEntry;
import 'shell_test.dart' show demoAt;

const wide = Size(1400, 900);
const compact = Size(1024, 768);
const phone = Size(390, 844);

/// The demo at [location], at [size].
Future<void> demoOpenAt(WidgetTester tester, Size size, String location) async {
  tester.binding.platformDispatcher.defaultRouteNameTestValue = location;
  addTearDown(tester.binding.platformDispatcher.clearDefaultRouteNameTestValue);
  await demoAt(tester, size);
}

/// The vertical position of each of [labels] in the rail.
List<double> tops(WidgetTester tester, List<String> labels) => [
  for (final label in labels)
    tester
        .getTopLeft(
          find.descendant(
            of: find.byType(SectionRail),
            matching: find.text(label),
          ),
        )
        .dy,
];

void main() {
  group('a window lower than 480', () {
    ShellForm formOf(WidgetTester tester) =>
        OoBreakpoints.frame.of(tester.element(find.byType(ShellFrame)));

    testWidgets('keeps the icon rail where its width gives the labelled one, '
        'as a phone on its side with room to spare', (tester) async {
      await demoAt(tester, const Size(1400, 420));
      expect(formOf(tester), ShellForm.iconRail);
      expect(find.text('WORK'), findsNothing);
    });

    testWidgets('and a window as wide and taller has the labelled rail', (
      tester,
    ) async {
      await demoAt(tester, const Size(1400, 900));
      expect(formOf(tester), ShellForm.labelledRail);
    });

    testWidgets('a phone on its side, 844 by 390, has the drawer, not the '
        'phone bar, with the page under the top bar', (tester) async {
      await demoAt(tester, const Size(844, 390));
      expect(find.byKey(ShellFrame.phoneBarKey), findsNothing);
      expect(find.byTooltip('Open navigation menu'), findsOneWidget);
      expect(find.text('Command overview'), findsOneWidget);
    });
  });

  group('the groups', () {
    test('every page but her pages, your agents, the New Mission form and the account page is in one group', () {
      final grouped = [for (final group in OoRailGroup.values) ...group.pages];
      expect(grouped.toSet(), hasLength(grouped.length));
      expect(
        grouped.toSet(),
        OoPage.values.toSet()
          ..remove(OoPage.roster)
          ..remove(OoPage.pages)
          ..remove(OoPage.ownAgent)
          ..remove(OoPage.newMission)
          ..remove(OoPage.profile),
      );
    });

    test('a group with nothing the person may see is left out', () {
      final groups = OoRailGroup.of(const [
        OoPage.overview,
        OoPage.stations,
        OoPage.audit,
      ]);
      expect(groups.map((group) => group.$1), [
        OoRailGroup.work,
        OoRailGroup.machines,
        OoRailGroup.administration,
      ]);
      expect(groups.last.$2, [OoPage.audit]);
    });

    testWidgets('at 1400 the labels stand above their pages, in order', (
      tester,
    ) async {
      await demoAt(tester, const Size(1400, 1550));
      final ordered = tops(tester, [
        'WORK',
        'Overview',
        'Missions',
        'Runs',
        'Green Ink',
        'Charges',
        'Briefings',
        'Reports',
        'Sleepers',
        'OPERATIONS AND PEOPLE',
        'Operations',
        'Agents',
        'QUARTERMASTER',
        'Loadouts',
        'Overlays',
        'MCP Servers',
        'Account Pools',
        'Sandboxes',
        'Secrets',
        'MACHINES',
        'Stations',
        'Theaters',
        'ADMINISTRATION',
        'System settings',
        'Timeline',
        'Audit',
      ]);
      expect(ordered, [...ordered]..sort());
    });

    testWidgets(
      'a person with no administration pages sees no Administration label',
      (tester) async {
        tester.view.physicalSize = wide;
        tester.view.devicePixelRatio = 1;
        addTearDown(tester.view.reset);
        final board = MissionBoard(
          apiOrigin: Uri.parse('https://oo.example'),
          pollInterval: null,
        );
        addTearDown(board.dispose);
        board.accessToken = 't';
        board.loading = false;
        board.userSession = const UserSessionSummary(
          personId: 'ana',
          name: 'ana',
          displayName: null,
          groups: [],
          expiresAt: 0,
          operations: [
            UserOperationAccess(operationId: 'G', actions: ['mission.read']),
          ],
        );
        await tester.pumpWidget(
          OuterOfficeApp(board: board, desktopWindows: false),
        );
        await tester.pumpAndSettle();
        expect(find.text('ADMINISTRATION'), findsNothing);
        expect(find.text('WORK'), findsOneWidget);
        expect(find.text('MACHINES'), findsOneWidget);
      },
    );
  });

  group('per width', () {
    testWidgets('1024 is icons, each label on hover and to a screen reader', (
      tester,
    ) async {
      await demoAt(tester, const Size(1024, 1550));
      expect(tester.getSize(find.byType(SectionRail)).width, ooIconRailWidth);
      expect(find.text('WORK'), findsNothing);
      for (final page in OoRailGroup.values.expand((group) => group.pages)) {
        if (page == OoPage.access || page == OoPage.compartments) continue;
        expect(
          find.descendant(
            of: find.byType(SectionRail),
            matching: find.byWidgetPredicate(
              (widget) => widget is Tooltip && widget.message == page.label,
            ),
          ),
          findsOneWidget,
          reason: page.label,
        );
      }
      // A screen reader gets the label from the entry, which is a button.
      final entry = find.ancestor(
        of: find.byKey(SectionRail.entryKey('missions')),
        matching: find.byWidgetPredicate(
          (widget) =>
              widget is Semantics &&
              widget.properties.label == 'Missions' &&
              widget.properties.button == true,
        ),
      );
      expect(entry, findsOneWidget);
    });

    testWidgets('a phone has a bottom bar and More opens the rest', (
      tester,
    ) async {
      final semantics = tester.ensureSemantics();
      await demoAt(tester, phone);
      final bar = find.byKey(ShellFrame.phoneBarKey);
      for (final label in [
        'Overview',
        'Missions',
        'Runs',
        'Green Ink',
        'More',
      ]) {
        expect(
          find.descendant(of: bar, matching: find.text(label)),
          findsOneWidget,
          reason: label,
        );
      }
      expect(find.byTooltip('Open navigation menu'), findsNothing);
      await tester.tap(find.descendant(of: bar, matching: find.text('More')));
      await tester.pumpAndSettle();
      // The rest is a sheet holding the labelled rail, with its groups.
      final sheet = find.byType(SectionRail);
      expect(sheet, findsOneWidget);
      for (final group in [
        'WORK',
        'OPERATIONS AND PEOPLE',
        'QUARTERMASTER',
        'MACHINES',
        'ADMINISTRATION',
      ]) {
        final heading = find.descendant(of: sheet, matching: find.text(group));
        await tester.ensureVisible(heading);
        await tester.pumpAndSettle();
        expect(heading.hitTestable(), findsOneWidget, reason: group);
      }
      final audit = find.descendant(of: sheet, matching: find.text('Audit'));
      await tester.ensureVisible(audit);
      await tester.pumpAndSettle();
      await tester.tap(audit);
      await tester.pumpAndSettle();
      expect(find.byType(SectionRail), findsNothing);
      expectBarEntry(tester, 'More', selected: true);
      await tester.tap(
        find.descendant(of: bar, matching: find.text('Missions')),
      );
      await tester.pumpAndSettle();
      expectBarEntry(tester, 'Missions', selected: true);
      expectBarEntry(tester, 'More', selected: false);
      semantics.dispose();
    });
  });

  group('a deep link lands on its entry', () {
    for (final size in [wide, compact]) {
      testWidgets('at ${size.width}', (tester) async {
        await demoOpenAt(tester, size, '/audit');
        expect(
          tester.widget<SectionRail>(find.byType(SectionRail)).selected,
          OoPage.audit.id,
        );
      });
    }

    testWidgets('on a phone in the bar', (tester) async {
      final semantics = tester.ensureSemantics();
      await demoOpenAt(tester, phone, '/runs');
      expectBarEntry(tester, 'Runs', selected: true);
      semantics.dispose();
    });

    testWidgets('in the drawer at a tablet width', (tester) async {
      await demoOpenAt(tester, const Size(800, 1000), '/stations');
      await tester.tap(find.byTooltip('Open navigation menu'));
      await tester.pumpAndSettle();
      expect(
        tester.widget<SectionRail>(find.byType(SectionRail)).selected,
        OoPage.stations.id,
      );
    });
  });

  group('the keyboard', () {
    for (final size in [wide, compact]) {
      testWidgets('reaches every entry at ${size.width}, and Enter opens it', (
        tester,
      ) async {
        await demoAt(tester, size);
        final wanted = {
          for (final section
              in tester.widget<SectionRail>(find.byType(SectionRail)).sections)
            section.id,
        };
        FocusNode? focused() => FocusManager.instance.primaryFocus;
        String? entryOf(FocusNode? node) {
          String? found;
          node?.context?.visitAncestorElements((element) {
            final key = element.widget.key;
            if (key is ValueKey<String> && key.value.startsWith('section ')) {
              found = key.value.substring('section '.length);
              return false;
            }
            return true;
          });
          return found;
        }

        // Tab stops on the selected entry; the arrows go through the rest.
        var at = 0;
        for (; at < 80 && entryOf(focused()) == null; at++) {
          await tester.sendKeyEvent(LogicalKeyboardKey.tab);
          await tester.pump();
        }
        expect(entryOf(focused()), OoPage.overview.id);
        final reached = <String>{};
        for (var i = 0; i < wanted.length + 2; i++) {
          final id = entryOf(focused());
          if (id != null) reached.add(id);
          await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
          await tester.pump();
        }
        expect(reached, containsAll(wanted));
        // End goes to the last entry, Up to the one before it: Audit is the last of the
        // groups, Compartments are not in the demo.
        await tester.sendKeyEvent(LogicalKeyboardKey.end);
        await tester.pump();
        expect(entryOf(focused()), OoPage.audit.id);
        await tester.sendKeyEvent(LogicalKeyboardKey.enter);
        await tester.pumpAndSettle();
        expect(
          tester.widget<SectionRail>(find.byType(SectionRail)).selected,
          OoPage.audit.id,
        );
      });
    }
  });

  group('the top bar', () {
    for (final size in [wide, compact, phone]) {
      testWidgets('every icon says what it is at ${size.width}', (
        tester,
      ) async {
        await demoAt(tester, size);
        final bar = find.byType(AppBar);
        final buttons = tester.widgetList<IconButton>(
          find.descendant(of: bar, matching: find.byType(IconButton)),
        );
        expect(buttons, isNotEmpty);
        for (final button in buttons) {
          expect(button.tooltip, isNotEmpty, reason: '${button.icon}');
        }
      });
    }

    testWidgets('the bell shows a badge only with something to count', (
      tester,
    ) async {
      await demoAt(tester, wide);
      final badge = tester.widget<Badge>(
        find.descendant(
          of: find.byType(AttentionBell),
          matching: find.byType(Badge),
        ),
      );
      expect(badge.isLabelVisible, isTrue);

      tester.view.physicalSize = wide;
      final empty = MissionBoard(
        apiOrigin: Uri.parse('https://oo.example'),
        pollInterval: null,
      );
      addTearDown(empty.dispose);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: AttentionBell(board: empty, pages: const [], onOpen: (_) {}),
          ),
        ),
      );
      expect(tester.widget<Badge>(find.byType(Badge)).isLabelVisible, isFalse);
    });

    testWidgets('search says what it covers and when nothing matches', (
      tester,
    ) async {
      await demoAt(tester, wide);
      expect(find.text(OoSearch.hint), findsOneWidget);
      await tester.tap(find.text(OoSearch.hint));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField).last, 'zzz-nothing');
      await tester.pumpAndSettle();
      expect(find.text('No matches in the loaded board'), findsOneWidget);
      await tester.enterText(find.byType(TextField).last, 'mission-021');
      await tester.pumpAndSettle();
      expect(find.text('Results in the loaded board'), findsOneWidget);
      await tester.tap(find.text('Mission mission-021'));
      await tester.pumpAndSettle();
      // It opens the Mission, not just its page.
      expect(
        find.descendant(
          of: find.byType(OoEntityHeader),
          matching: find.text('mission-021'),
        ),
        findsNWidgets(2),
      );
    });

    testWidgets('search lists as many results as ai6.cfg says, and says so', (
      tester,
    ) async {
      tester.view.physicalSize = wide;
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final board = MissionBoard(
        apiOrigin: Uri.parse('https://oo.example'),
        demo: true,
        pollInterval: null,
        limits: const OoLimits(pages: PageSettings(search: 2)),
      );
      addTearDown(board.dispose);
      await tester.pumpWidget(
        OuterOfficeApp(board: board, desktopWindows: false),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.text(OoSearch.hint));
      await tester.pumpAndSettle();
      expect(find.textContaining('First 2 of '), findsOneWidget);
      expect(find.text('Mission mission-021'), findsNothing);
    });
  });
}
