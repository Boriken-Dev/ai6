import 'dart:convert';
import 'dart:io';

import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart'
    show ChatTranscript, ChatTranscriptState;
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

// What a growing answer costs the chat in a long conversation, counted per streamed piece: the
// entries the transcript's fold went over, the elements built again and the time.

/// How many entries the long conversations of these tests hold, and how many pieces one answer
/// grows by.
const conversationEntries = 500;
const answerPieces = 200;

/// What one streamed piece cost, on average.
class Cost {
  Cost(
    this.name,
    this.visited,
    this.keptTurns,
    this.foldedTurns,
    this.rebuilt,
    this.byType,
    this.micros,
  );

  final String name;
  final double visited;
  final double keptTurns;
  final double foldedTurns;
  final double rebuilt;
  final Map<String, double> byType;
  final double micros;

  double of(String type) => byType[type] ?? 0;

  /// The [count] types built again most.
  String top(int count) =>
      (byType.entries.toList()..sort((a, b) => b.value.compareTo(a.value)))
          .take(count)
          .map((e) => '${e.key}:${e.value.toStringAsFixed(1)}')
          .join(',');

  @override
  String toString() =>
      'COST $name: per piece visited=${visited.toStringAsFixed(1)} '
      'keptTurns=${keptTurns.toStringAsFixed(1)} '
      'foldedTurns=${foldedTurns.toStringAsFixed(1)} '
      'rebuilt=${rebuilt.toStringAsFixed(1)} '
      'itemViews=${of('TranscriptItemView').toStringAsFixed(1)} '
      'boxes=${of('MessageBox').toStringAsFixed(1)} '
      'proposals=${of('ProposalCard').toStringAsFixed(1)} '
      'views=${of('AssistantViewCard').toStringAsFixed(1)} '
      'micros=${micros.toStringAsFixed(0)} top=${top(24)}';
}

/// Streams [pieces] with [piece] and counts what each cost.
Future<Cost> measure(
  WidgetTester tester,
  String name, {
  required void Function(int piece) piece,
  int pieces = answerPieces,
}) async {
  final state = tester.state<ChatTranscriptState>(find.byType(ChatTranscript));
  final fold = state.fold;
  final visited = fold.visited;
  final kept = fold.keptTurns;
  final folded = fold.foldedTurns;
  var rebuilt = 0;
  final byType = <String, int>{};
  debugOnRebuildDirtyWidget = (element, builtOnce) {
    rebuilt++;
    final type = element.widget.runtimeType.toString();
    byType[type] = (byType[type] ?? 0) + 1;
  };
  final clock = Stopwatch();
  try {
    for (var i = 0; i < pieces; i++) {
      clock.start();
      piece(i);
      await tester.pump();
      clock.stop();
    }
  } finally {
    debugOnRebuildDirtyWidget = null;
  }
  return Cost(
    name,
    (fold.visited - visited) / pieces,
    (fold.keptTurns - kept) / pieces,
    (fold.foldedTurns - folded) / pieces,
    rebuilt / pieces,
    {for (final e in byType.entries) e.key: e.value / pieces},
    clock.elapsedMicroseconds / pieces,
  );
}

/// The types of the elements built outside the transcript over [pieces] of [piece]. The builder
/// right above the transcript, which is what listens for it, counts as the transcript.
Future<List<String>> builtAround(
  WidgetTester tester, {
  required void Function(int piece) piece,
  int pieces = 5,
}) async {
  final transcript = tester.element(find.byType(ChatTranscript));
  Element? listener;
  transcript.visitAncestorElements((element) {
    listener = element;
    return false;
  });
  final built = <String>[];
  debugOnRebuildDirtyWidget = (element, builtOnce) {
    var within = identical(element, listener);
    element.visitAncestorElements((above) {
      within = within || identical(above, listener);
      return !within;
    });
    if (!within) built.add('${element.widget.runtimeType}');
  };
  try {
    for (var i = 0; i < pieces; i++) {
      piece(i);
      await tester.pump();
      await tester.pump();
    }
  } finally {
    debugOnRebuildDirtyWidget = null;
  }
  return built;
}

/// [count] entries of Moneypenny's conversation, ten to a turn.
List<Map<String, Object?>> history(int count) {
  final table = jsonDecode(
    File('test/fixtures/assistant_views.json').readAsStringSync(),
  )['valid']['table'];
  final entries = <Map<String, Object?>>[];
  var at = 1000.0;
  Map<String, Object?> entry(
    String role,
    String text, [
    Map<String, Object?>? data,
  ]) => {'role': role, 'text': text, 'at': at += 1, 'data': ?data};
  while (entries.length < count) {
    final n = entries.length ~/ 10;
    entries.addAll([
      entry('person', 'Question $n: what changed on the Stations?'),
      entry('tools', 'mcp__moneypenny__stations', {
        'source': 'mcp__moneypenny__stations',
        'ok': true,
        'scope': {'operation_id': 'G'},
      }),
      entry('tools', 'mcp__moneypenny__held_briefs', {
        'source': 'mcp__moneypenny__held_briefs',
        'ok': n.isEven,
        'scope': <String, Object?>{},
        if (!n.isEven) 'reason': 'not allowed',
      }),
      entry(
        'moneypenny',
        'Answer $n: the Stations are fine.\n\n- one\n- two\n\n`code` and **bold**.',
      ),
      entry('proposal', 'Set limits $n', {
        'id': 'proposal-$n',
        'tool': 'propose_station_settings',
        'summary': 'Set Station worker limits $n',
        'request': {
          'method': 'PUT',
          'path': '/v1/user/stations/worker/settings',
          'body': {'max_concurrent_missions': 6},
        },
        'needs': {'action': 'station.configure', 'on': 'station:worker'},
        'status': n.isEven ? 'done' : 'cancelled',
        'result': 'AI6 answered 200',
      }),
      entry('view', '', {'id': 'view-$n', 'view': table}),
      entry('navigation', 'Look here $n', {
        'id': 'nav-$n',
        'route': {'page': 'audit', 'operation_id': 'G'},
        'label': 'Look here $n',
      }),
      entry('notice', 'Changed a file', {'diff': '@@ -1 +1 @@\n-old\n+new\n'}),
      entry('permission', 'Run the tests $n', {
        'id': 'permission-$n',
        'title': 'Run the tests $n',
        'kind': 'execute',
        'input': 'cargo test',
        'status': 'allowed',
        'allow_label': 'Allow once',
        'refuse_label': 'Refuse',
      }),
      entry('moneypenny', 'Second answer $n.'),
    ]);
  }
  return entries.sublist(0, count);
}

/// Lets the list reach its end, which it does over a few frames while it learns the heights, and follows it.
Future<void> settle(WidgetTester tester) async {
  for (var i = 0; i < 40; i++) {
    await tester.pump(const Duration(milliseconds: 100));
  }
  tester.state<ChatTranscriptState>(find.byType(ChatTranscript)).jumpToLatest();
  for (var i = 0; i < 10; i++) {
    await tester.pump(const Duration(milliseconds: 100));
  }
  expect(
    tester.state<ChatTranscriptState>(find.byType(ChatTranscript)).following,
    isTrue,
  );
}
