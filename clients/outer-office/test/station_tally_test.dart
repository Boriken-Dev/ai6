import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/theme/oo_theme.dart';

import 'routes_test.dart' show browserBackTo;
import 'shell_test.dart' show demoAt;

StationSummary _station(String id, String state) => StationSummary(
  stationId: id,
  healthy: state == 'online' || state == 'degraded',
  headquarters: false,
  seen: 0,
  roles: const ['execution'],
  running: 1,
  capacity: 4,
  operations: const [],
  degraded: state == 'degraded'
      ? const [
          StationDegradation(
            kind: 'library',
            subject: 'claude.dll',
            reason: 'not loaded',
          ),
        ]
      : const [],
  stopped: state == 'stopped'
      ? const StationStopped(until: 2e9, reason: 'deploy', by: 'alice')
      : null,
);

StationBoardSummary _stations(Map<String, String> states) =>
    StationBoardSummary(
      headquartersStation: null,
      stations: [
        for (final MapEntry(:key, :value) in states.entries)
          _station(key, value),
      ],
    );

const _everyState = {
  'st-d': 'dark',
  'st-c': 'stopped',
  'st-b': 'degraded',
  'st-a': 'online',
};

Future<MissionBoard> _open(
  WidgetTester tester,
  Map<String, String> states, {
  double width = 1400,
}) async {
  final board = await demoAt(tester, Size(width, 2400));
  board.stationBoard = _stations(states);
  await browserBackTo(tester, '/audit');
  await browserBackTo(tester, '/overview');
  return board;
}

/// A count of the tile as it is written: the number stays with its word, and a dot with the
/// count before it.
String _tally(List<String> counts) =>
    counts.map((count) => count.replaceAll(' ', '\u00a0')).join('\u00a0· ');

Finder _chip(String label) => find.widgetWithText(ChoiceChip, label);

/// The names in the Stations list, of those in [_everyState].
List<String> _listed(WidgetTester tester) => [
  for (final id in _everyState.keys)
    if (find
        .descendant(
          of: find.byKey(const ValueKey('overview-list-Stations')),
          matching: find.text(id),
        )
        .evaluate()
        .isNotEmpty)
      id,
];

void main() {
  for (final width in [1400.0, 420.0]) {
    testWidgets('the Stations tile counts each state in its colour, $width', (
      tester,
    ) async {
      await _open(tester, _everyState, width: width);
      final tile = find.text(
        _tally(['1 online', '1 degraded', '1 stopped', '1 dark']),
      );
      expect(tile, findsOneWidget);
      final paragraph = tester.renderObject<RenderParagraph>(
        find.descendant(of: tile, matching: find.byType(RichText)),
      );
      expect(paragraph.didExceedMaxLines, isFalse, reason: 'the line is whole');

      final tokens = OoTokens.of(tester.element(tile));
      final colours = <String, Color?>{};
      tester.widget<Text>(tile).textSpan!.visitChildren((span) {
        if (span case TextSpan(:final text?, :final style)) {
          colours[text.replaceAll('\u00a0', ' ').trim()] = style?.color;
        }
        return true;
      });
      expect(colours['1 online'], tokens.success);
      expect(colours['1 degraded'], tokens.warning);
      expect(colours['1 stopped'], tokens.muted);
      expect(colours['1 dark'], tokens.danger);
    });
  }

  testWidgets('the panels under the tiles start on one line', (tester) async {
    await _open(tester, _everyState);
    double top(String noun) =>
        tester.getTopLeft(find.byKey(ValueKey('overview-search-$noun'))).dy;
    expect(top('Stations'), top('Operations'));
  });

  testWidgets('there is a filter for each state that has a Station', (
    tester,
  ) async {
    await _open(tester, _everyState);
    for (final (label, id) in [
      ('Online  1', 'st-a'),
      ('Degraded  1', 'st-b'),
      ('Stopped  1', 'st-c'),
      ('Dark  1', 'st-d'),
    ]) {
      await tester.ensureVisible(_chip(label));
      await tester.tap(_chip(label));
      await tester.pumpAndSettle();
      expect(_listed(tester), [id], reason: label);
    }
  });

  testWidgets('a state with no Station is neither counted nor offered', (
    tester,
  ) async {
    await _open(tester, {'st-c': 'stopped', 'st-d': 'dark'});
    expect(find.text(_tally(['1 stopped', '1 dark'])), findsOneWidget);
    expect(_chip('Stopped  1'), findsOneWidget);
    expect(_chip('Dark  1'), findsOneWidget);
    expect(_chip('Online  0'), findsNothing);
    expect(_chip('Degraded  0'), findsNothing);
  });

  testWidgets('a filter whose last Station changed state gives way to All', (
    tester,
  ) async {
    final board = await _open(tester, {'st-a': 'online', 'st-b': 'degraded'});
    await tester.ensureVisible(_chip('Degraded  1'));
    await tester.tap(_chip('Degraded  1'));
    await tester.pumpAndSettle();
    expect(_listed(tester), ['st-b']);

    board.stationBoard = _stations({'st-a': 'online', 'st-b': 'online'});
    // A new height lays the page out again, as the next read of the board would.
    tester.view.physicalSize = const Size(1400, 2300);
    await tester.pumpAndSettle();
    expect(_listed(tester), ['st-b', 'st-a']);
    expect(tester.widget<ChoiceChip>(_chip('All  2').last).selected, isTrue);
  });
}
