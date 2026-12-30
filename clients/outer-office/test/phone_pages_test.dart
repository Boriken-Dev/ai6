import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/routes/oo_route.dart';
import 'package:outer_office/shell/oo_shell.dart';
import 'package:outer_office/widgets/oo_phone.dart';

import 'rail_test.dart' show demoOpenAt;

const _sizes = [Size(360, 780), Size(412, 915)];

/// The first thing a person comes to each page for, in the demo.
const _wanted = {
  OoPage.overview: 'quill waits for green ink',
  OoPage.missions: 'tax-table-2027',
  OoPage.runs: 'close-november',
  OoPage.greenInk: 'Waiting for green ink',
  OoPage.agents: '007',
  OoPage.pools: 'claude-team/alpha',
  OoPage.operations: 'atlas',
  OoPage.stations: 'station-control-01',
  OoPage.theaters: 'Theater local',
  OoPage.sleepers: 'ci-failures',
  OoPage.reports: 'The release notes name an old',
  OoPage.audit: 'Mission create requested',
  OoPage.timeline: 'Resume applied',
  OoPage.briefings: 'Review the role catalog',
  OoPage.loadouts: 'review-tools',
  OoPage.mcpServers: 'filesystem',
  OoPage.overlays: 'engineering',
  OoPage.tasks: 'Proposed by your assistant',
};

String _at(OoPage page) => OoRoute(page).location.replaceFirst('app:', '');

Future<void> _open(WidgetTester tester, Size size, String location) async {
  await demoOpenAt(tester, size, location);
  await tester.pump(const Duration(milliseconds: 300));
}

void main() {
  for (final size in _sizes) {
    final width = size.width.round();
    for (final MapEntry(key: page, value: first) in _wanted.entries) {
      testWidgets('at $width px ${page.id} starts with what it is for', (
        tester,
      ) async {
        await _open(tester, size, _at(page));
        final found = find.textContaining(first).hitTestable();
        expect(found, findsWidgets);
        final bar = tester.getBottomLeft(find.byType(AppBar).first).dy;
        expect(tester.getTopLeft(found.first).dy - bar, lessThan(200));
        expect(find.text(page.purpose), findsNothing);
      });
    }
  }

  testWidgets('the page\'s name opens the sentence about it', (tester) async {
    await _open(tester, _sizes.first, _at(OoPage.pools));
    await tester.tap(find.byKey(const Key('page-purpose')));
    await tester.pumpAndSettle();
    expect(find.text(OoPage.pools.purpose), findsOneWidget);
  });

  testWidgets('a search is an icon, then a field, then a chip that takes it '
      'off', (tester) async {
    await _open(tester, _sizes.first, _at(OoPage.pools));
    expect(find.byType(TextField).hitTestable(), findsNothing);
    await tester.tap(find.byKey(const ValueKey('open-search')));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField).hitTestable(), 'beta');
    await tester.pumpAndSettle(const Duration(milliseconds: 400));
    expect(find.text('claude-team/alpha').hitTestable(), findsNothing);
    await tester.tap(find.byTooltip('Close search'));
    await tester.pumpAndSettle();
    final chip = find.byKey(const ValueKey('filter-text'));
    expect(chip, findsOneWidget);
    await tester.tap(
      find.descendant(of: chip, matching: find.byTooltip('Remove this filter')),
    );
    await tester.pumpAndSettle(const Duration(milliseconds: 400));
    expect(chip, findsNothing);
    expect(find.text('claude-team/alpha').hitTestable(), findsOneWidget);
  });

  testWidgets('a press anywhere on a row unfolds it and selects no text', (
    tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.android;
    try {
      await _open(tester, _sizes.first, _at(OoPage.stations));
      expect(find.textContaining('No word').hitTestable(), findsNothing);
      final before = find.byType(RichText).hitTestable().evaluate().length;
      await tester.tap(find.text('station-control-01'));
      await tester.pumpAndSettle();
      expect(
        find.byType(RichText).hitTestable().evaluate().length,
        greaterThan(before),
      );
      expect(find.byType(AdaptiveTextSelectionToolbar), findsNothing);
    } finally {
      debugDefaultTargetPlatformOverride = null;
    }
  });

  for (final (page, label) in [
    (OoPage.agents, 'Add Agent'),
    (OoPage.operations, 'Add Operation'),
    (OoPage.loadouts, 'Add loadout'),
  ]) {
    testWidgets('$label is at the thumb and every tool is a finger wide', (
      tester,
    ) async {
      final size = _sizes.first;
      await _open(tester, size, _at(page));
      final action = find.text(label).hitTestable();
      expect(action, findsOneWidget);
      expect(tester.getCenter(action).dy, greaterThan(size.height * 3 / 4));
      final tools = find.descendant(
        of: find.byType(OoToolRow),
        matching: find.byType(IconButton),
      );
      expect(tools, findsWidgets);
      for (var i = 0; i < tools.evaluate().length; i++) {
        final box = tester.getSize(tools.at(i));
        expect(box.width, greaterThanOrEqualTo(ooTouch));
        expect(box.height, greaterThanOrEqualTo(ooTouch));
      }
    });
  }

  testWidgets('a wide window keeps its fields and has no phone row', (
    tester,
  ) async {
    await _open(tester, const Size(1280, 900), _at(OoPage.pools));
    expect(find.byType(OoToolRow), findsNothing);
    expect(find.text(OoPage.pools.purpose), findsOneWidget);
  });
}
