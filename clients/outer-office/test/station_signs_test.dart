import 'package:caney/shell.dart' show CommandPalette;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/station_watch.dart';
import 'package:outer_office/theme/oo_decor.dart';
import 'package:outer_office/theme/oo_theme.dart';

import 'command_palette_test.dart' show openPalette, query;
import 'routes_test.dart' show browserBackTo;
import 'shell_test.dart' show demoAt;

/// Each state a Station can be in: its word, and the sign and colour that say the same.
final _states =
    <String, ({String word, IconData icon, Color Function(OoTokens) color})>{
      'st-a': (
        word: 'Online',
        icon: Icons.check_circle,
        color: (t) => t.success,
      ),
      'st-b': (
        word: 'Degraded',
        icon: Icons.warning_amber,
        color: (t) => t.warning,
      ),
      'st-c': (
        word: 'Stopped on purpose',
        icon: Icons.stop_circle_outlined,
        color: (t) => t.muted,
      ),
      'st-d': (word: 'Dark', icon: Icons.link_off, color: (t) => t.danger),
    };

StationSummary _station(String id) => StationSummary(
  stationId: id,
  healthy: id == 'st-a' || id == 'st-b',
  headquarters: false,
  seen: 0,
  roles: const ['execution'],
  running: 0,
  capacity: 4,
  operations: const [],
  degraded: id == 'st-b'
      ? const [
          StationDegradation(
            kind: 'library',
            subject: 'claude.dll',
            reason: 'not loaded',
          ),
        ]
      : const [],
  stopped: id == 'st-c'
      ? const StationStopped(until: 2e9, reason: 'deploy', by: 'alice')
      : null,
  theaters: id == 'st-a'
      ? const [
          TheaterSummary(id: 'here', access: 'local'),
          TheaterSummary(id: 'gone', access: 'ssh', unavailable: 'no route'),
          TheaterSummary(
            id: 'bare',
            access: 'ssh',
            requires: TheaterRequirements(tools: ['git']),
          ),
        ]
      : const [],
);

Future<MissionBoard> _open(WidgetTester tester) async {
  final board = await demoAt(tester, const Size(1400, 1600));
  board.stationBoard = StationBoardSummary(
    headquartersStation: null,
    stations: [for (final id in _states.keys) _station(id)],
  );
  return board;
}

void main() {
  for (final MapEntry(key: id, value: state) in _states.entries) {
    testWidgets('a ${state.word} Station has that sign beside its word', (
      tester,
    ) async {
      await _open(tester);
      await browserBackTo(tester, '/stations?station_id=$id');

      void shows(Finder icon, String where) {
        final sign = tester.widget<Icon>(icon);
        final tokens = OoTokens.of(tester.element(icon));
        expect(sign.icon, state.icon, reason: '$where: the sign');
        expect(sign.color, state.color(tokens), reason: '$where: its colour');
      }

      final header = find.byKey(const ValueKey('hub-online'));
      expect(
        find.descendant(of: header, matching: find.text(state.word)),
        findsOneWidget,
        reason: 'the header says ${state.word}',
      );
      shows(
        find.descendant(of: header, matching: find.byType(Icon)),
        'the header',
      );

      final card = find.byType(StationCard);
      final word = find.descendant(of: card, matching: find.text(state.word));
      final line = find.ancestor(of: word, matching: find.byType(Row)).first;
      shows(find.descendant(of: line, matching: find.byType(Icon)), 'the card');

      final row = find.byKey(ValueKey('station-row-$id'));
      final rowSign = find
          .descendant(of: row, matching: find.byType(Icon))
          .first;
      shows(rowSign, 'the list');
      // The row has no word of its own, so the sign carries it.
      expect(tester.widget<Icon>(rowSign).semanticLabel, state.word);

      await browserBackTo(tester, '/overview');
      final entry = find.byWidgetPredicate(
        (widget) =>
            widget is Row && widget.children.any((c) => c is OoStatusDot),
      );
      final stationEntry = find.ancestor(of: find.text(id), matching: entry);
      final dot = find.descendant(
        of: stationEntry,
        matching: find.byType(OoStatusDot),
      );
      await tester.ensureVisible(stationEntry);
      expect(
        tester.widget<OoStatusDot>(dot).color,
        state.color(OoTokens.of(tester.element(dot))),
        reason: 'Overview: the dot',
      );
      if (state.word != 'Online') {
        expect(
          find.descendant(
            of: stationEntry,
            matching: find.textContaining(state.word.toLowerCase()),
          ),
          findsOneWidget,
          reason: 'Overview: the word beside the dot',
        );
      }

      await openPalette(tester);
      await query(tester, id);
      expect(
        find.descendant(
          of: find.byType(CommandPalette),
          matching: find.text(state.word.toLowerCase()),
        ),
        findsOneWidget,
        reason: 'the search says the same word',
      );
    });
  }

  testWidgets('a Theater chip shows what is wrong with the Theater', (
    tester,
  ) async {
    await _open(tester);
    await browserBackTo(tester, '/stations?station_id=st-a');

    Icon sign(String theater) => tester.widget<Icon>(
      find.descendant(
        of: find.widgetWithText(ActionChip, 'Theater $theater'),
        matching: find.byType(Icon),
      ),
    );
    final tokens = OoTokens.of(tester.element(find.byType(StationCard)));
    expect((sign('here').icon, sign('here').color), (Icons.computer, null));
    expect(
      (sign('gone').icon, sign('gone').color),
      (Icons.link_off, tokens.danger),
    );
    expect(
      (sign('bare').icon, sign('bare').color),
      (Icons.build_outlined, tokens.warning),
    );
  });
}
