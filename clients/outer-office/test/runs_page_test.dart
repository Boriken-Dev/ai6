import 'dart:async';
import 'dart:convert' show jsonEncode, utf8;

import 'package:caney/caney.dart' show ListDetail;
import 'package:caney/terminal.dart' show TerminalScreenView;
import 'package:flutter/foundation.dart'
    show TargetPlatform, debugDefaultTargetPlatformOverride;
import 'package:flutter/rendering.dart' show RenderParagraph;
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/chat_layout.dart' show isChatChord;
import 'package:outer_office/main.dart';
import 'package:outer_office/routes/oo_route.dart';
import 'package:outer_office/shell/attention_summary.dart' show Attention;
import 'package:outer_office/shell/oo_freshness.dart' show OoTime, ooClock;
import 'package:outer_office/shell/oo_shell.dart' show OoPage;
import 'package:outer_office/shell/run_detail.dart' show RunDetail;
import 'package:outer_office/shell/runs_page.dart';
import 'package:outer_office/terminal/open_runs.dart';
import 'package:outer_office/terminal/run_connection.dart';
import 'package:outer_office/terminal/run_terminal.dart';
import 'package:outer_office/terminal/run_terminal_host.dart';
import 'package:outer_office/widgets/oo_data_table.dart'
    show OoDensity, OoTablePreferences;

import 'package:http/http.dart' as http;
import 'package:http/testing.dart' as http_testing;

import 'green_ink_test.dart' show FakeGreenInk, pendingRequest, signedIn;

import 'package:caney/shell.dart' show SearchField;

RunSummary _run(
  String id, {
  String state = 'working',
  String? reason,
  Attention? attention,
  double at = 100,
  int sequence = 1,
  String mission = 'mission-007',
  String operation = 'G',
}) => RunSummary(
  operationId: operation,
  missionId: mission,
  runId: id,
  state: state,
  reason: reason,
  attention: attention,
  sequence: sequence,
  updatedAt: at,
  agent: '007',
);

/// A signed-in board whose Runs are [runs]; the green ink routes are [gateway]'s.
Future<MissionBoard> _board(FakeGreenInk gateway, List<RunSummary> runs) async {
  final board = await signedIn(gateway);
  board.runs = runs;
  return board;
}

/// The Runs page in a space of [width] by 800, as the shell gives a page: the route it is at is
/// kept here and changes as the page asks.
class _Host extends StatefulWidget {
  const _Host({
    super.key,
    required this.board,
    required this.width,
    this.start,
  });

  final MissionBoard board;
  final double width;
  final OoRoute? start;

  @override
  State<_Host> createState() => _HostState();
}

class _HostState extends State<_Host> {
  late OoRoute route = widget.start ?? const OoRoute(OoPage.runs);

  @override
  Widget build(BuildContext context) => Align(
    alignment: Alignment.topLeft,
    child: SizedBox(
      width: widget.width,
      height: 800,
      child: RunsPage(
        board: widget.board,
        route: route,
        onRoute: (next) => setState(() => route = next),
      ),
    ),
  );
}

Future<void> _show(
  WidgetTester tester,
  MissionBoard board,
  double width, {
  OoRoute? route,
}) async {
  tester.view.physicalSize = Size(width + 40, 900);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    boardThemedApp(
      board,
      title: 'Runs',
      home: Scaffold(
        body: _Host(key: UniqueKey(), board: board, width: width, start: route),
      ),
    ),
  );
  await tester.pumpAndSettle();
}

Finder _row(String id) => find.byKey(ValueKey(('run-row', id)));

final _openRun = const OoRoute(OoPage.runs)
    .withField('operation_id', 'G')
    .withField('run_id', 'r1');

/// The Runs page with Run `r1` open, whose terminal draws [output] and sends to [sent]: the test
/// holds the Run open as another view would, until the page holds it too.
Future<(MissionBoard, RunTerminalSession)> _showTerminal(
  WidgetTester tester,
  StreamController<List<int>> output,
  List<String> sent,
) async {
  await tester.runAsync(loadRunTerminal);
  final board = await _board(FakeGreenInk(), [_run('r1')]);
  final session = RunTerminalSession(
    output: output.stream,
    onInput: (bytes) => sent.add(utf8.decode(bytes)),
  );
  final key = (tester.view.viewId, 'r1');
  board.openRuns.open(
    key,
    () => OpenRun(RunConnection(board: board, run: board.runs.single), session),
  );
  await _show(tester, board, 1200, route: _openRun);
  board.openRuns.close(key);
  return (board, session);
}

void main() {
  final clock = ooClock;
  setUp(() => ooClock = () => DateTime.utc(2026, 12, 23, 12));
  tearDown(() {
    ooClock = clock;
    OoTablePreferences.runsAsTable.value = false;
  });

  testWidgets('A Run\'s terminal is kept while the Run is open', (
    tester,
  ) async {
    final output = StreamController<List<int>>();
    addTearDown(() => unawaited(output.close()));
    final (board, session) = await _showTerminal(tester, output, []);
    output.add(utf8.encode('printed before\r\n'));
    await tester.pumpAndSettle();

    void kept(String when) {
      expect(board.openRuns.length, 1, reason: when);
      expect(
        tester.widget<RunTerminal>(find.byType(RunTerminal)).session,
        same(session),
        reason: when,
      );
      expect(session.screen.text(), contains('printed before'), reason: when);
    }

    kept('opened');
    final view = tester.widget<TerminalScreenView>(
      find.byType(TerminalScreenView),
    );
    expect(view.label, startsWith('Terminal of Mission '));
    expect(view.label, endsWith(', Run r1'));
    // Only in a browser does this chord reach the program without it.
    expect(view.leaves, same(isChatChord));
    await tester.tap(find.text('Context'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Terminal'));
    await tester.pumpAndSettle();
    kept('after another tab');
    await _show(tester, board, 800, route: _openRun);
    kept('in a narrower window');
    await _show(tester, board, 1200, route: _openRun);
    await tester.tap(find.byTooltip('Open as a page'));
    await tester.pumpAndSettle();
    kept('on the Run\'s own page');

    await _show(tester, board, 1200);
    expect(board.openRuns.length, 0);
    expect(output.hasListener, isFalse, reason: 'closed with the Run');
  });

  testWidgets('A slash typed in a Run\'s terminal is the program\'s', (
    tester,
  ) async {
    OoTablePreferences.runsAsTable.value = true;
    final output = StreamController<List<int>>();
    addTearDown(() => unawaited(output.close()));
    final sent = <String>[];
    final (_, session) = await _showTerminal(tester, output, sent);
    session.writeLease = true;
    await tester.tap(find.byType(RunTerminal));
    await tester.pumpAndSettle();
    sent.clear();
    await tester.sendKeyEvent(LogicalKeyboardKey.slash, character: '/');
    await tester.pumpAndSettle();
    await tester.sendKeyEvent(LogicalKeyboardKey.keyA, character: 'a');
    await tester.pumpAndSettle();
    expect(sent, ['/', 'a']);
  });

  testWidgets('Runs open in groups by the gateway\'s word, with counts, the '
      'oldest wait first', (tester) async {
    final board = await _board(FakeGreenInk(), [
      _run('now-b', attention: Attention.worthALook, state: 'stalled', at: 50),
      _run(
        'ask-new',
        attention: Attention.needsPerson,
        state: 'blocked',
        reason: 'green-ink',
        at: 90,
      ),
      _run(
        'ask-old',
        attention: Attention.needsPerson,
        state: 'blocked',
        reason: 'green-ink',
        at: 10,
      ),
      _run('busy', at: 80),
      _run('quiet', state: 'done', at: 30),
    ]);
    addTearDown(board.dispose);
    await _show(tester, board, 1000);
    for (final heading in [
      'Needs a person, 2',
      'Worth a look, 1',
      'Going on, 1',
      'Finished, 1',
    ]) {
      expect(find.bySemanticsLabel(heading), findsOneWidget, reason: heading);
    }
    double top(String id) => tester.getTopLeft(_row(id)).dy;
    expect(top('ask-old'), lessThan(top('ask-new')));
    expect(top('ask-new'), lessThan(top('now-b')));
    expect(top('now-b'), lessThan(top('busy')));
    expect(top('busy'), lessThan(top('quiet')));
  });

  testWidgets('a word the gateway does not give leaves a Run where it stands, '
      'and an unknown word is worth a look', (tester) async {
    final board = await _board(FakeGreenInk(), [
      RunSummary.fromJson({
        'operation_id': 'G',
        'mission_id': 'm',
        'run_id': 'later-1',
        'state': 'working',
        'sequence': 1,
        'attention': 'a_word_from_later',
      }),
      _run('plain-1'),
    ]);
    addTearDown(board.dispose);
    await _show(tester, board, 1000);
    expect(find.bySemanticsLabel('Worth a look, 1'), findsOneWidget);
    expect(find.bySemanticsLabel('Going on, 1'), findsOneWidget);
  });

  testWidgets('a sorted column or a filter on state is one plain list, and '
      'the table is a choice that is kept', (tester) async {
    final board = await _board(FakeGreenInk(), [
      _run('a-1', attention: Attention.needsPerson, state: 'blocked'),
      _run('b-1'),
    ]);
    addTearDown(board.dispose);
    await _show(
      tester,
      board,
      1000,
      route: const OoRoute(OoPage.runs).withField('sort', 'updated'),
    );
    expect(find.bySemanticsLabel(RegExp('^Needs a person')), findsNothing);
    expect(_row('a-1'), findsOneWidget);
    expect(_row('b-1'), findsOneWidget);

    await _show(
      tester,
      board,
      1000,
      route: const OoRoute(OoPage.runs).withField('state', 'blocked'),
    );
    expect(find.bySemanticsLabel(RegExp('^Needs a person')), findsNothing);
    expect(_row('a-1'), findsOneWidget);
    expect(_row('b-1'), findsNothing);

    await _show(tester, board, 1000);
    await tester.tap(find.text('Table'));
    await tester.pumpAndSettle();
    expect(OoTablePreferences.runsAsTable.value, isTrue);
    // The table's bar, folded where its filters do not fit beside its tools.
    expect(find.byTooltip('Search'), findsOneWidget);
    expect(_row('a-1'), findsNothing);
  });

  testWidgets('a row shows no ID; the Run\'s heading has its first eight '
      'characters and its menu copies the whole', (tester) async {
    final board = await _board(FakeGreenInk(), [
      _run('0123456789-long-run-id'),
    ]);
    addTearDown(board.dispose);
    final copied = <String>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'Clipboard.setData') {
          copied.add((call.arguments as Map)['text'] as String);
        }
        return null;
      },
    );
    addTearDown(
      () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        null,
      ),
    );
    await _show(tester, board, 1200);
    // The group view has no column of IDs: the ID is in the Run's heading and menu.
    expect(find.textContaining('01234567'), findsNothing);
    await tester.tap(_row('0123456789-long-run-id'));
    await tester.pumpAndSettle();
    expect(find.textContaining('Run 01234567'), findsOneWidget);
    expect(find.text('0123456789-long-run-id'), findsNothing);
    await tester.tap(find.byTooltip('Run menu'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Copy Run ID'));
    await tester.pumpAndSettle();
    expect(copied, ['0123456789-long-run-id']);
  });

  testWidgets('the Run stands beside the list from 1040 and is a page of its '
      'own below, and Back returns to the list as it was', (tester) async {
    final board = await _board(FakeGreenInk(), [
      _run('beside-1', attention: Attention.worthALook, state: 'stalled'),
      _run('other-1'),
    ]);
    addTearDown(board.dispose);
    await _show(tester, board, 1040);
    await tester.tap(_row('beside-1'));
    await tester.pumpAndSettle();
    expect(find.byType(RunDetail), findsOneWidget);
    expect(_row('other-1'), findsOneWidget, reason: 'the list is beside it');
    expect(find.byTooltip('Back to the Runs'), findsNothing);

    await _show(tester, board, 1039);
    await tester.tap(_row('beside-1'));
    await tester.pumpAndSettle();
    expect(find.byType(RunDetail), findsOneWidget);
    expect(_row('other-1').hitTestable(), findsNothing, reason: 'a page');
    await tester.tap(find.byTooltip('Back to the Runs'));
    await tester.pumpAndSettle();
    expect(find.byType(RunDetail), findsNothing);
    expect(_row('other-1'), findsOneWidget);
  });

  testWidgets('the open Run holds its request; signing from it records it '
      'and stays on the Run, never saying the step worked', (tester) async {
    final gateway = FakeGreenInk();
    final board = await _board(gateway, [
      _run(
        'provider-id-007',
        state: 'blocked',
        reason: 'green-ink',
        attention: Attention.needsPerson,
      ),
    ]);
    addTearDown(board.dispose);
    await _show(tester, board, 1200);
    await tester.tap(_row('provider-id-007'));
    await tester.pumpAndSettle();
    expect(find.text('Review and sign…'), findsOneWidget);
    expect(find.text('Let 007 push main'), findsOneWidget);
    expect(find.text('Approve…'), findsNothing);

    await tester.tap(find.text('Review and sign…'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Approve'));
    await tester.pumpAndSettle();

    final posts = gateway.requests
        .where((request) => request.url.path.endsWith('/approve'))
        .length;
    expect(posts, 1);
    expect(find.byType(RunDetail), findsOneWidget);
    expect(find.text('Recorded'), findsOneWidget);
    expect(find.text('You signed the push in green ink'), findsOneWidget);
    expect(find.text('Waiting for the Run.'), findsOneWidget);
    expect(find.textContaining('worked'), findsNothing);
    expect(find.text('Review and sign…'), findsNothing);
  });

  testWidgets('offline the request\'s buttons are off and say that signing '
      'needs a connection', (tester) async {
    final gateway = FakeGreenInk();
    final board = await _board(gateway, [
      _run(
        'provider-id-007',
        state: 'blocked',
        reason: 'green-ink',
        attention: Attention.needsPerson,
      ),
    ]);
    addTearDown(board.dispose);
    await _show(tester, board, 1200);
    await tester.tap(_row('provider-id-007'));
    await tester.pumpAndSettle();
    expect(find.text('Signing needs a connection.'), findsNothing);
    FilledButton sign() => tester.widget<FilledButton>(
      find.widgetWithText(FilledButton, 'Review and sign…'),
    );
    expect(sign().onPressed, isNotNull);
    // The gateway gives no answer to the board: what is shown is the last it said.
    gateway.down = true;
    await board.refresh();
    await tester.pumpAndSettle();
    expect(board.unreachable, isTrue);
    expect(find.text('Signing needs a connection.'), findsOneWidget);
    expect(sign().onPressed, isNull);
    expect(
      tester
          .widget<OutlinedButton>(
            find.widgetWithText(OutlinedButton, 'Reject…'),
          )
          .onPressed,
      isNull,
    );
  });

  testWidgets('a request revised while the Run was read signs nothing, names '
      'both revisions and reads the new one in the same Run', (tester) async {
    final gateway = FakeGreenInk()
      ..refuseDecision = () => http.Response(
        jsonEncode({
          'error': 'you read revision 1; revision 2 waits now',
          'signed': 1,
          'waiting': 2,
          'awaiting': 'person',
          'revised_by': 'quill',
          'revised_at': 1_798_000_300.0,
        }),
        409,
      );
    final board = await _board(gateway, [
      _run(
        'provider-id-007',
        state: 'blocked',
        reason: 'green-ink',
        attention: Attention.needsPerson,
      ),
    ]);
    addTearDown(board.dispose);
    await _show(tester, board, 1200);
    await tester.tap(_row('provider-id-007'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Review and sign…'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Approve'));
    await tester.pumpAndSettle();
    expect(
      find.text(
        'Nothing was signed. quill changed the request while you were '
        'reading. You read revision 1; revision 2 is waiting now.',
      ),
      findsOneWidget,
    );
    expect(find.text('Recorded'), findsNothing);
    expect(find.text('Approve'), findsNothing, reason: 'no signing from there');

    gateway
      ..refuseDecision = null
      ..customRequest = {...pendingRequest(), 'revision': 2};
    await tester.tap(find.text('Read revision 2'));
    await tester.pumpAndSettle();
    expect(find.byType(RunDetail), findsOneWidget);
    expect(find.text('Revision 2'), findsWidgets);
    expect(find.text('Review and sign…'), findsOneWidget);
  });

  testWidgets('after a signature the next Run that waits for a person is named '
      'and offered, not opened', (tester) async {
    final board = await _board(FakeGreenInk(), [
      _run(
        'provider-id-007',
        state: 'blocked',
        reason: 'green-ink',
        attention: Attention.needsPerson,
        at: 10,
      ),
      _run(
        'nextwait-run-2',
        state: 'blocked',
        reason: 'green-ink',
        attention: Attention.needsPerson,
        at: 50,
      ),
    ]);
    addTearDown(board.dispose);
    await _show(tester, board, 1200);
    await tester.tap(_row('provider-id-007'));
    await tester.pumpAndSettle();
    // Where the buttons of the request stood: a press meant for them, late, must open nothing.
    // Beside the list the four do not fit: two buttons and the menu of the other two.
    final stood = [
      for (final button in [
        find.text('Review and sign…'),
        find.text('Reject…'),
        find.byTooltip('More actions'),
      ])
        tester.getRect(button),
    ];
    await tester.tap(find.text('Review and sign…'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Approve'));
    await tester.pumpAndSettle();
    final open = tester.getRect(find.widgetWithText(TextButton, 'Open it'));
    for (final rect in stood) {
      expect(
        open.overlaps(rect),
        isFalse,
        reason: 'Open it must not stand where a button of the request stood',
      );
    }
    for (final rect in stood) {
      await tester.tapAt(rect.center);
      await tester.pumpAndSettle();
      expect(
        find.text('Recorded'),
        findsOneWidget,
        reason: 'a late press opens no Run',
      );
    }
    expect(find.textContaining('Next waiting: '), findsOneWidget);
    expect(find.textContaining('Run nextwait'), findsOneWidget);
    expect(find.text('Recorded'), findsOneWidget, reason: 'the same Run stays');
    await tester.tap(find.text('Open it'));
    await tester.pumpAndSettle();
    expect(find.text('Recorded'), findsNothing);
  });

  testWidgets(
    'a signature is recorded though the Station has not moved the Run '
    'on yet: its request is no longer offered for signing',
    (tester) async {
      final gateway = FakeGreenInk();
      // As the board answers it after the signature: nothing about the Run is new.
      final board = await _board(gateway, [
        _run(
          'provider-id-007',
          state: 'blocked',
          reason: 'green-ink',
          attention: Attention.needsPerson,
          sequence: 3,
        ),
      ]);
      addTearDown(board.dispose);
      await _show(tester, board, 1200);
      await tester.tap(_row('provider-id-007'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Review and sign…'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Approve'));
      await tester.pumpAndSettle();
      expect(find.text('Recorded'), findsOneWidget);
      expect(find.text('Review and sign…'), findsNothing);
    },
  );

  testWidgets('two presses on Review and sign, and two on Approve, before the '
      'page draws again are one dialog and one decision', (tester) async {
    final gateway = FakeGreenInk();
    final board = await _board(gateway, [
      _run(
        'provider-id-007',
        state: 'blocked',
        reason: 'green-ink',
        attention: Attention.needsPerson,
        at: 10,
      ),
    ]);
    addTearDown(board.dispose);
    await _show(tester, board, 1200);
    await tester.tap(_row('provider-id-007'));
    await tester.pumpAndSettle();
    // Two taps here are a double click on the text of the page as well.
    final review = tester.widget<FilledButton>(
      find.widgetWithText(FilledButton, 'Review and sign…'),
    );
    review.onPressed!();
    review.onPressed!();
    await tester.pumpAndSettle();
    expect(find.byType(AlertDialog), findsOneWidget);
    final approve = tester.getCenter(find.text('Approve'));
    await tester.tapAt(approve);
    await tester.tapAt(approve);
    await tester.pumpAndSettle();
    expect(
      gateway.requests.where((sent) => sent.url.path.endsWith('/approve')),
      hasLength(1),
    );
    expect(find.byType(RunDetail), findsOneWidget);
    expect(find.text('Recorded'), findsOneWidget);
  });

  for (final width in [420.0, 1200.0]) {
    testWidgets('presses that go on at the place of Open it decide nothing of '
        'the Run it opens, $width wide', (tester) async {
      final gateway = FakeGreenInk();
      final board = await _board(gateway, [
        _run(
          'provider-id-007',
          state: 'blocked',
          reason: 'green-ink',
          attention: Attention.needsPerson,
          at: 10,
        ),
        _run(
          'nextwait-run-2',
          state: 'blocked',
          reason: 'green-ink',
          attention: Attention.needsPerson,
          at: 50,
        ),
      ]);
      addTearDown(board.dispose);
      await _show(tester, board, width);
      final both = board.runs;
      await tester.tap(_row('provider-id-007'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Review and sign…'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Approve'));
      await tester.pumpAndSettle();
      board.runs = both;
      // The next Run asks a question whose answers are all given: one press would send them.
      gateway
        ..decided = false
        ..customRequest = {
          ...pendingRequest(),
          'id': 'ask-next',
          'run_id': 'nextwait-run-2',
          'question': true,
          'form': {
            'type': 'object',
            'properties': {
              'sure': {'type': 'boolean', 'default': true},
            },
          },
        };
      gateway.requests.clear();
      final place = tester.getCenter(find.text('Open it'));
      for (var press = 0; press < 6; press++) {
        await tester.tapAt(place);
        await tester.pump(const Duration(milliseconds: 60));
      }
      await tester.pumpAndSettle();
      expect(
        tester.widget<RunDetail>(find.byType(RunDetail)).run.runId,
        'nextwait-run-2',
      );
      expect(find.byType(AlertDialog), findsNothing);
      expect(
        gateway.requests.where(
          (sent) => sent.method != 'GET' && sent.url.path.contains('green-ink'),
        ),
        isEmpty,
      );
    });
  }

  for (final (what, filter) in [
    ('shows every Operation', null),
    ('is filtered to the signed Run\'s', 'G'),
  ]) {
    testWidgets('Open it opens the next Run of another Operation and narrows '
        'nothing, in a list that $what', (tester) async {
      final board = await _board(FakeGreenInk(), [
        _run(
          'provider-id-007',
          state: 'blocked',
          reason: 'green-ink',
          attention: Attention.needsPerson,
          at: 10,
        ),
        _run(
          'nextwait-run-2',
          state: 'blocked',
          reason: 'green-ink',
          attention: Attention.needsPerson,
          at: 50,
          operation: 'L',
        ),
      ]);
      addTearDown(board.dispose);
      await _show(
        tester,
        board,
        1200,
        route: filter == null
            ? null
            : const OoRoute(OoPage.runs).withField('operation_id', filter),
      );
      final both = board.runs;
      await tester.tap(_row('provider-id-007'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Review and sign…'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Approve'));
      await tester.pumpAndSettle();
      board.runs = both;
      await tester.tap(find.text('Open it'));
      await tester.pumpAndSettle();

      expect(find.text('Recorded'), findsNothing);
      final open = tester.widget<RunDetail>(find.byType(RunDetail));
      expect(open.run.runId, 'nextwait-run-2');
      final route = tester.state<_HostState>(find.byType(_Host)).route;
      // The list stays as the person had it, whether or not it holds the Run that opens.
      expect(route['operation_id'], isNull);
      expect(_row('provider-id-007'), findsOneWidget);
      expect(
        _row('nextwait-run-2'),
        filter == null ? findsOneWidget : findsNothing,
      );
    });
  }

  group('an address that names a Run', () {
    OoRoute runs([Map<String, Object?> fields = const {}]) =>
        fields.entries.fold(
          const OoRoute(OoPage.runs),
          (route, field) => route.withField(field.key, field.value),
        );

    Future<MissionBoard> two() async {
      final board = await _board(FakeGreenInk(), [
        _run('gee-run-1'),
        _run('gee-run-2'),
        _run('ell-run-1', operation: 'L'),
      ]);
      addTearDown(board.dispose);
      return board;
    }

    OoRoute at(WidgetTester tester) =>
        tester.state<_HostState>(find.byType(_Host)).route;

    /// What a link does: the page is given another address.
    Future<void> follow(WidgetTester tester, OoRoute route) async {
      final host = tester.state<_HostState>(find.byType(_Host));
      // ignore: invalid_use_of_protected_member
      host.setState(() => host.route = route);
      await tester.pumpAndSettle();
    }

    String open(WidgetTester tester) =>
        tester.widget<RunDetail>(find.byType(RunDetail)).run.runId;

    final linked = {'operation_id': 'G', 'run_id': 'gee-run-1'};

    testWidgets('opens it and filters nothing when the person filtered '
        'nothing', (tester) async {
      final board = await two();
      await _show(tester, board, 1200);
      await follow(tester, runs(linked));

      expect(open(tester), 'gee-run-1');
      expect(_row('ell-run-1'), findsOneWidget);
      expect(find.text('Clear filters'), findsNothing);
    });

    testWidgets('filters nothing when it is the first the page is given', (
      tester,
    ) async {
      final board = await two();
      await _show(tester, board, 1200, route: runs(linked));

      expect(open(tester), 'gee-run-1');
      expect(_row('ell-run-1'), findsOneWidget);
      expect(find.text('Clear filters'), findsNothing);
    });

    testWidgets('keeps the person\'s own filter, and shows the Run open though '
        'the list does not hold it', (tester) async {
      final board = await two();
      await _show(tester, board, 1200, route: runs({'operation_id': 'L'}));
      // Another page, and back by a link: the page is another one.
      await _show(tester, board, 1200, route: runs(linked));

      expect(open(tester), 'gee-run-1');
      expect(_row('ell-run-1'), findsOneWidget);
      expect(_row('gee-run-1'), findsNothing);
      expect(_row('gee-run-2'), findsNothing);
    });

    testWidgets('a row opened from a filtered list, and closed, leaves the '
        'filter', (tester) async {
      final board = await two();
      await _show(tester, board, 1200, route: runs({'operation_id': 'L'}));
      await tester.tap(_row('ell-run-1'));
      await tester.pumpAndSettle();
      expect(open(tester), 'ell-run-1');
      expect(_row('gee-run-1'), findsNothing);

      await follow(tester, runs(linked));
      expect(open(tester), 'gee-run-1');
      expect(_row('gee-run-1'), findsNothing);

      // Beside the list the Run has no button to close it; the list's own close is asked.
      tester.widget<ListDetail>(find.byType(ListDetail)).onClose();
      await tester.pumpAndSettle();
      expect(find.byType(RunDetail), findsNothing);
      expect(at(tester)['operation_id'], 'L');
      expect(at(tester)['run_id'], isNull);
    });

    testWidgets('a filter cleared while the Run is open is cleared, and the '
        'Run stays open', (tester) async {
      final board = await two();
      await _show(tester, board, 1200, route: runs({'operation_id': 'L'}));
      await follow(tester, runs(linked));
      expect(_row('gee-run-2'), findsNothing);

      await tester.tap(find.byKey(const ValueKey(('operation_id', 'L'))));
      await tester.pumpAndSettle();
      expect(open(tester), 'gee-run-1');
      expect(_row('gee-run-2'), findsOneWidget);
      expect(at(tester)['run_id'], 'gee-run-1');
      expect(at(tester)['operation_id'], 'G');
    });

    testWidgets('an Operation with no Run filters', (tester) async {
      final board = await two();
      await _show(tester, board, 1200);
      await follow(tester, runs({'operation_id': 'L'}));

      expect(_row('ell-run-1'), findsOneWidget);
      expect(_row('gee-run-1'), findsNothing);
    });
  });

  testWidgets('a Run that needs a person with no request to read says so and '
      'offers a retry and Green Ink', (tester) async {
    final gateway = FakeGreenInk()..customRequest = null;
    final board = await _board(gateway, [
      _run(
        'unseen-run-1',
        state: 'blocked',
        reason: 'green-ink',
        attention: Attention.needsPerson,
      ),
    ]);
    addTearDown(board.dispose);
    await _show(tester, board, 1200);
    await tester.tap(_row('unseen-run-1'));
    await tester.pumpAndSettle();
    expect(find.text('Its request could not be read.'), findsOneWidget);
    expect(find.text('Try again'), findsOneWidget);
    expect(find.text('Open Green Ink'), findsOneWidget);
  });

  group('a Run that waits for a signature', () {
    Future<void> open(
      WidgetTester tester,
      FakeGreenInk gateway,
      List<String> actions,
    ) async {
      final board = await signedIn(gateway, actions: actions);
      addTearDown(board.dispose);
      board.runs = [
        _run(
          'unseen-run-1',
          state: 'blocked',
          reason: 'green-ink',
          attention: Attention.needsPerson,
        ),
      ];
      await _show(tester, board, 1200);
      await tester.tap(_row('unseen-run-1'));
      await tester.pumpAndSettle();
    }

    for (final (who, actions) in const [
      ('may read the Operation', ['mission.read']),
      ('may do neither', ['station.read']),
    ]) {
      testWidgets('tells one who $who that somebody else has to sign, and '
          'offers no retry', (tester) async {
        await open(tester, FakeGreenInk(), actions);
        expect(
          find.text('This Run waits for somebody to sign its request.'),
          findsOneWidget,
        );
        expect(find.textContaining('(approval.decide)'), findsOneWidget);
        expect(find.text('Its request could not be read.'), findsNothing);
        expect(find.text('Try again'), findsNothing);
      });
    }

    for (final (who, actions) in const [
      ('may sign', ['mission.read', 'approval.decide']),
      ('may only read', ['mission.read']),
    ]) {
      testWidgets('keeps Try again for one who $who when the read failed', (
        tester,
      ) async {
        await open(tester, FakeGreenInk()..failing.add('G'), actions);
        expect(find.text('Its request could not be read.'), findsOneWidget);
        expect(find.text('Try again'), findsOneWidget);
        expect(
          find.text('This Run waits for somebody to sign its request.'),
          findsNothing,
        );
      });
    }
  });

  testWidgets('an Operation is its name in the table, the filter menu and its '
      'chip, and the search finds it by that name', (tester) async {
    final board = await _board(FakeGreenInk(), [_run('named-1')]);
    addTearDown(board.dispose);
    board.userSession = const UserSessionSummary(
      personId: 'p',
      name: 'p',
      displayName: 'P',
      groups: [],
      expiresAt: 0,
      operations: [
        UserOperationAccess(
          operationId: 'G',
          name: 'harbor',
          actions: ['mission.read', 'run.read'],
        ),
      ],
      stations: [],
    );
    await _show(tester, board, 1200);
    await tester.enterText(find.byType(SearchField), 'harbo');
    await tester.pump(const Duration(milliseconds: 400));
    await tester.pumpAndSettle();
    expect(_row('named-1'), findsOneWidget, reason: 'found by the name');

    await tester.tap(find.byKey(const ValueKey('operation_id')));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(TextButton, 'harbor'));
    await tester.pumpAndSettle();
    expect(find.text('Operation: harbor'), findsOneWidget);

    OoTablePreferences.runsAsTable.value = true;
    await _show(tester, board, 1200);
    expect(find.text('harbor'), findsOneWidget);
    expect(find.text('G'), findsNothing);
  });

  // The widths the design names, with the chat docked (400 of the page) or not: the Run that
  // needs a person is in view without a scroll, and Sign is in view on its Run.
  for (final (window, docked) in [
    (599.0, false),
    (600.0, false),
    (899.0, false),
    (900.0, false),
    (1199.0, false),
    (1200.0, false),
    (1200.0, true),
    (1440.0, false),
    (1440.0, true),
  ]) {
    testWidgets('at $window px${docked ? ', docked' : ''} the first Run that '
        'needs a person and Sign are in view', (tester) async {
      final gateway = FakeGreenInk();
      final board = await _board(gateway, [
        for (var index = 0; index < 8; index++)
          _run('going-$index', at: 100.0 + index),
        _run(
          'provider-id-007',
          state: 'blocked',
          reason: 'green-ink',
          attention: Attention.needsPerson,
          at: 5,
        ),
      ]);
      addTearDown(board.dispose);
      // What a page is given: the window less the rail (none, compact or labelled) and the chat.
      final rail = window < 900 ? 0.0 : (window < 1200 ? 72.0 : 226.0);
      final page = window - rail - (docked ? 400 : 0);
      await _show(tester, board, page);
      expect(_row('provider-id-007'), findsOneWidget);
      final first = tester.getRect(_row('provider-id-007'));
      expect(first.bottom, lessThanOrEqualTo(800), reason: 'in view');
      await tester.tap(_row('provider-id-007'));
      await tester.pumpAndSettle();
      final sign = find.text('Review and sign…');
      expect(sign, findsOneWidget);
      final rect = tester.getRect(sign);
      expect(rect.bottom, lessThanOrEqualTo(800), reason: 'Sign in view');
      expect(rect.left, greaterThanOrEqualTo(0));
      expect(rect.right, lessThanOrEqualTo(page));
    });
  }

  group('the preview\'s data shows the page', () {
    MissionBoard demoBoard() {
      final board = MissionBoard(
        apiOrigin: Uri.parse('https://oo.example'),
        demo: true,
        pollInterval: null,
        client: http_testing.MockClient(
          (request) => throw StateError('the preview sent ${request.url}'),
        ),
      );
      addTearDown(board.dispose);
      return board;
    }

    testWidgets('every group is drawn, the one that needs a person first '
        'with its count filled', (tester) async {
      await _show(tester, demoBoard(), 1200);
      for (final heading in [
        'Needs a person, 2',
        'Worth a look, 2',
        'Going on, 3',
        'Finished, 2',
      ]) {
        expect(find.bySemanticsLabel(heading), findsOneWidget, reason: heading);
      }
      BoxDecoration count(RunGroup group) =>
          tester
                  .widget<DecoratedBox>(
                    find.byKey(ValueKey(('group-count', group))),
                  )
                  .decoration
              as BoxDecoration;
      expect(count(RunGroup.needsPerson).color, isNotNull);
      for (final group in [
        RunGroup.worthALook,
        RunGroup.goingOn,
        RunGroup.finished,
      ]) {
        expect(count(group).color, isNull, reason: '$group is outlined');
      }
      // Finished has a tick, and not a pause sign.
      expect(find.byIcon(Icons.check), findsWidgets);
    });

    testWidgets('its Missions and Operations are named, none of them twice', (
      tester,
    ) async {
      await _show(tester, demoBoard(), 1200);
      for (final (id, mission, operation) in [
        ('4f1c09d2-preview-run-010', 'release-2-4', 'harbor'),
        ('7be2a410-preview-run-011', 'close-november', 'ledger'),
        ('preview-run-008', 'image-cdn', 'atlas'),
        ('c93d58e1-preview-run-012', 'hero-refresh', 'atlas'),
        ('preview-run-007', 'flaky-login-test', 'harbor'),
        ('1a6f7c33-preview-run-013', 'es-translations', 'atlas'),
        ('e07b9d25-preview-run-014', 'tax-table-2027', 'ledger'),
        ('58d1c4aa-preview-run-015', 'deps-weekly', 'harbor'),
        ('preview-run-021', 'api-docs', 'harbor'),
      ]) {
        for (final word in [mission, operation]) {
          expect(
            find.descendant(of: _row(id), matching: find.text(word)),
            findsOneWidget,
            reason: '$id says $word',
          );
        }
      }
    });

    testWidgets('the state column starts at one place in every row, and why '
        'stands under the words', (tester) async {
      await _show(tester, demoBoard(), 1200);
      Finder in_(String id, String text) =>
          find.descendant(of: _row(id), matching: find.text(text));
      final lefts = {
        for (final (id, words) in [
          ('4f1c09d2-preview-run-010', 'blocked · green ink'),
          ('c93d58e1-preview-run-012', 'failed'),
          ('e07b9d25-preview-run-014', 'queued'),
          ('58d1c4aa-preview-run-015', 'done'),
        ])
          words: tester.getTopLeft(in_(id, words)).dx,
      };
      expect(lefts.values.toSet(), hasLength(1), reason: '$lefts');
      expect(
        tester
            .getTopLeft(
              find.byKey(
                const ValueKey(('run-note', 'c93d58e1-preview-run-012')),
              ),
            )
            .dx,
        lefts['failed'],
      );
    });

    testWidgets(
      'a narrow list puts the state and why under the Mission, whole, '
      'with the age beside the Mission',
      (tester) async {
        await _show(tester, demoBoard(), 420);
        const id = '7be2a410-preview-run-011';
        final words = find.descendant(
          of: _row(id),
          matching: find.text('ended, waits for a check'),
        );
        final handle = find.descendant(
          of: _row(id),
          matching: find.text('close-november'),
        );
        expect(
          tester.getTopLeft(words).dy,
          greaterThanOrEqualTo(tester.getBottomLeft(handle).dy),
        );
        expect(
          tester
              .renderObject<RenderParagraph>(
                find.descendant(of: words, matching: find.byType(RichText)),
              )
              .didExceedMaxLines,
          isFalse,
        );
        final age = find.descendant(
          of: _row(id),
          matching: find.byType(OoTime),
        );
        expect(
          tester.getCenter(age).dy,
          closeTo(tester.getCenter(handle).dy, 4),
        );
      },
    );

    testWidgets('a row: the Mission over the Operation, the state with its '
        'words, why under it, the age at the end on one line, no ID', (
      tester,
    ) async {
      final board = demoBoard();
      await _show(tester, board, 1200);
      final ask = _row('4f1c09d2-preview-run-010');
      expect(
        find.descendant(of: ask, matching: find.text('release-2-4')),
        findsOneWidget,
      );
      expect(
        find.descendant(of: ask, matching: find.text('blocked · green ink')),
        findsOneWidget,
      );
      expect(
        find.descendant(
          of: ask,
          matching: find.text(
            'quill wants to push origin:refs/heads/release/2.4',
          ),
        ),
        findsOneWidget,
      );
      expect(
        find.descendant(
          of: _row('7be2a410-preview-run-011'),
          matching: find.text('ended, waits for a check'),
        ),
        findsOneWidget,
      );
      expect(
        find.descendant(
          of: _row('preview-run-008'),
          matching: find.text('No word from its Station for 22 min'),
        ),
        findsOneWidget,
      );
      expect(
        find.descendant(
          of: _row('c93d58e1-preview-run-012'),
          matching: find.text('Tests failed three times'),
        ),
        findsOneWidget,
      );
      // A Run the server says nothing about has no line under its state.
      expect(
        find.byKey(const ValueKey(('run-note', '1a6f7c33-preview-run-013'))),
        findsNothing,
      );
      // The age is one line, 7 min: not 'ago', no wrap.
      final age = find.descendant(of: ask, matching: find.text('7 min'));
      expect(age, findsOneWidget);
      expect(tester.getSize(age).height, lessThan(24));
      // No column of IDs in the group view.
      expect(find.textContaining('4f1c09d2'), findsNothing);
      expect(find.textContaining('preview-run'), findsNothing);
    });

    testWidgets('a row is as high as the density says, not taller', (
      tester,
    ) async {
      // Compact is caney's pointer height, which a desktop has.
      debugDefaultTargetPlatformOverride = TargetPlatform.windows;
      addTearDown(() => debugDefaultTargetPlatformOverride = null);
      final board = demoBoard();
      await _show(tester, board, 1200);
      final row = _row('1a6f7c33-preview-run-013');
      final comfortable = tester.getSize(row).height;
      OoTablePreferences.density.value = OoDensity.compact;
      addTearDown(
        () => OoTablePreferences.density.value = OoDensity.comfortable,
      );
      await tester.pumpAndSettle();
      final compact = tester.getSize(_row('1a6f7c33-preview-run-013')).height;
      expect(compact, lessThan(comfortable));
      expect(comfortable, lessThanOrEqualTo(56));
    });

    testWidgets('above the list: the search, the filters and the choice of '
        'groups or table in one row', (tester) async {
      await _show(tester, demoBoard(), 1600);
      final search = tester.getCenter(find.byType(SearchField));
      final filter = tester.getCenter(find.byKey(const ValueKey('state')));
      final choice = tester.getCenter(find.byKey(const ValueKey('runs-view')));
      expect(filter.dy, closeTo(search.dy, 4));
      expect(choice.dy, closeTo(search.dy, 4));
      await tester.enterText(find.byType(SearchField), 'hero');
      await tester.pump(const Duration(milliseconds: 400));
      await tester.pumpAndSettle();
      expect(_row('c93d58e1-preview-run-012'), findsOneWidget);
      expect(_row('1a6f7c33-preview-run-013'), findsNothing);
    });

    testWidgets('as a table the choice stays in the table\'s own row and the '
        'open Run\'s row is marked', (tester) async {
      OoTablePreferences.runsAsTable.value = true;
      await _show(tester, demoBoard(), 1400);
      expect(find.byKey(const ValueKey('runs-view')), findsOneWidget);
      // The table's search alone: the list's bar is not drawn over it.
      expect(find.byTooltip('Search'), findsOneWidget);
      expect(find.byKey(const ValueKey('current row')), findsNothing);
      await tester.tap(find.text('release-2-4'));
      await tester.pumpAndSettle();
      expect(find.byType(RunDetail), findsOneWidget);
      expect(find.byKey(const ValueKey('current row')), findsOneWidget);
    });

    testWidgets('the Run\'s heading has its ID on one line, in the 400 it has '
        'beside the list', (tester) async {
      await _show(tester, demoBoard(), 1100);
      await tester.tap(_row('4f1c09d2-preview-run-010'));
      await tester.pumpAndSettle();
      final id = find.text('Run 4f1c09d2');
      expect(id, findsOneWidget);
      expect(tester.getSize(id).height, lessThan(20));
    });

    testWidgets('the Run beside the list keeps the width somebody gave it, '
        'for the next Run and after a page of its own', (tester) async {
      final board = demoBoard();
      await _show(tester, board, 1400);
      await tester.tap(_row('4f1c09d2-preview-run-010'));
      await tester.pumpAndSettle();
      final first = tester.getSize(find.byType(RunDetail)).width;
      await tester.drag(
        find.bySemanticsLabel('Resize the Run beside the list'),
        const Offset(-80, 0),
      );
      await tester.pumpAndSettle();
      final given = tester.getSize(find.byType(RunDetail)).width;
      expect(given, isNot(closeTo(first, 1)));
      await tester.tap(_row('7be2a410-preview-run-011'));
      await tester.pumpAndSettle();
      expect(tester.getSize(find.byType(RunDetail)).width, closeTo(given, 1));
    });
  });
}
