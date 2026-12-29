import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/operation_names.dart';
import 'package:outer_office/shell/oo_freshness.dart';

import 'routes_test.dart' show browserBackTo;
import 'shell_test.dart' show demoAt;

/// A Station as `/v1/stations` gives it, polling [polls].
StationSummary _polling(List<Map<String, Object?>> polls) =>
    StationSummary.fromJson({
      'station_id': 'hq',
      'healthy': true,
      'headquarters': true,
      'seen': 20.0,
      'roles': ['control'],
      'running': 0,
      'capacity': 0,
      'operations': ['G'],
      'source_polls': polls,
    });

Map<String, Object?> _poll(
  String source,
  String state, [
  Map<String, Object?> rest = const {},
]) => {
  'operation_id': 'G',
  'source': source,
  'state': state,
  'every': 60.0,
  ...rest,
};

Future<void> _open(
  WidgetTester tester,
  StationSummary station,
  String location,
) async {
  final board = await demoAt(tester, const Size(1400, 1600));
  OperationNames.use(const {'G': 'Guatiao'});
  addTearDown(() => OperationNames.use(const {}));
  board.stationBoard = StationBoardSummary(
    headquartersStation: 'hq',
    stations: [station],
  );
  await browserBackTo(tester, location);
}

/// The section's row of [source].
Finder _row(String source) => find.byKey(ValueKey('source-poll-G/$source'));

Finder _in(String source, Finder what) =>
    find.descendant(of: _row(source), matching: what);

/// The row's time that begins with [prefix].
OoTime _time(WidgetTester tester, String source, String prefix) => tester
    .widgetList<OoTime>(_in(source, find.byType(OoTime)))
    .singleWhere((time) => time.prefix == prefix);

void main() {
  final station = _polling([
    _poll('gh', 'failed', {
      'last_started': 90.0,
      'last_completed': 95.0,
      'last_ok': 30.0,
      'deferred_until': 160.0,
      'failed': {'step': 'fetch', 'error': 'timed\u200bout'},
    }),
    _poll('jira', 'running', {
      'last_started': 40.0,
      'failed': {'step': 'deliver'},
    }),
    _poll('gitlab', 'waits_its_turn'),
  ]);

  testWidgets('a Station\'s page tells a poll that failed from one that hangs '
      'and one that never ran', (tester) async {
    await _open(tester, station, '/stations?station_id=hq');
    expect(_in('gh', find.text('Guatiao › gh: failed')), findsOneWidget);
    expect(
      _in('gh', find.text('Failed at fetch: timed<U+200B>out')),
      findsOneWidget,
      reason: 'a tracker\'s words hide nothing',
    );
    expect(_time(tester, 'gh', 'Began ').seconds, 90);
    expect(_time(tester, 'gh', 'Finished ').seconds, 95);
    expect(_time(tester, 'gh', 'Succeeded ').seconds, 30);
    expect(_time(tester, 'gh', 'Held back by its tracker, next ').seconds, 160);

    expect(
      _in('jira', find.text('The last one failed at deliver')),
      findsOneWidget,
      reason: 'its words are not this account\'s to read',
    );
    expect(_time(tester, 'jira', 'Began ').seconds, 40);
    expect(_in('jira', find.text('Finished never')), findsOneWidget);
    expect(_in('jira', find.text('Succeeded never')), findsOneWidget);

    expect(
      _in('gitlab', find.text('Guatiao › gitlab: waits its turn')),
      findsOneWidget,
      reason: 'a state this app does not know is shown as it came',
    );
    expect(_in('gitlab', find.text('Began never')), findsOneWidget);
  });

  testWidgets('the Stations page counts them on the Station\'s card', (
    tester,
  ) async {
    await _open(tester, station, '/stations');
    expect(
      find.text('Source polls: 1 failed, 1 running, 1 waits its turn'),
      findsOneWidget,
    );
  });

  testWidgets('a Station that reports no poll says nothing of them', (
    tester,
  ) async {
    await _open(tester, _polling(const []), '/stations?station_id=hq');
    expect(find.text('SOURCE POLLS'), findsNothing);
    await browserBackTo(tester, '/stations');
    expect(find.textContaining('Source polls'), findsNothing);
  });
}
