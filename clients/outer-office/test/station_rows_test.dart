import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';

import 'routes_test.dart' show browserBackTo;
import 'shell_test.dart' show demoAt;

const _name = 'station-control-01';

/// Expects the text [shown] to be drawn whole, not cut with an ellipsis.
void _expectWhole(WidgetTester tester, Finder shown) {
  final paragraph = tester.renderObject<RenderParagraph>(
    find.descendant(of: shown, matching: find.byType(RichText)),
  );
  expect(paragraph.didExceedMaxLines, isFalse, reason: 'cut: $shown');
}

void main() {
  for (final width in [1400.0, 420.0]) {
    testWidgets('a Station row shows its name and its state whole, $width', (
      tester,
    ) async {
      final board = await demoAt(tester, Size(width, 2400));
      board.stationBoard = StationBoardSummary(
        headquartersStation: _name,
        stations: [
          StationSummary(
            stationId: _name,
            healthy: true,
            headquarters: true,
            seen: 0,
            roles: const ['control'],
            running: 2,
            capacity: 4,
            operations: const [],
          ),
        ],
      );
      await browserBackTo(tester, '/audit');
      await browserBackTo(tester, '/overview');

      final list = find.byKey(const ValueKey('overview-list-Stations'));
      final name = find.descendant(of: list, matching: find.text(_name));
      final state = find.descendant(
        of: list,
        matching: find.text('HQS · 2 of 4 running'),
      );
      await tester.ensureVisible(state);
      await tester.pumpAndSettle();
      _expectWhole(tester, name);
      _expectWhole(tester, state);
      expect(
        tester.getTopLeft(state).dy,
        greaterThanOrEqualTo(tester.getBottomLeft(name).dy),
        reason: 'the state is under the name',
      );
      expect(tester.getTopLeft(state).dx, tester.getTopLeft(name).dx);
    });
  }
}
