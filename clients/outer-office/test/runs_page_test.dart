import 'dart:convert' show jsonEncode;

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/routes/oo_route.dart';
import 'package:outer_office/shell/attention_summary.dart' show Attention;
import 'package:outer_office/shell/oo_freshness.dart' show ooClock;
import 'package:outer_office/shell/oo_shell.dart' show OoPage;
import 'package:outer_office/shell/run_detail.dart' show RunDetail;
import 'package:outer_office/shell/runs_page.dart';
import 'package:outer_office/widgets/oo_data_table.dart'
    show OoTablePreferences;

import 'package:http/http.dart' as http;

import 'green_ink_test.dart' show FakeGreenInk, pendingRequest, signedIn;

RunSummary _run(
  String id, {
  String state = 'working',
  String? reason,
  Attention? attention,
  double at = 100,
  String mission = 'mission-007',
}) => RunSummary(
  operationId: 'G',
  missionId: mission,
  runId: id,
  state: state,
  reason: reason,
  attention: attention,
  sequence: 1,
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

void main() {
  final clock = ooClock;
  setUp(() => ooClock = () => DateTime.utc(2026, 12, 23, 12));
  tearDown(() {
    ooClock = clock;
    OoTablePreferences.runsAsTable.value = false;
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
    expect(find.byKey(const ValueKey('table-search')), findsOneWidget);
    expect(_row('a-1'), findsNothing);
  });

  testWidgets('a row shows the first eight characters of the ID, and the '
      'Run\'s menu copies the whole', (tester) async {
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
    expect(find.text('01234567'), findsOneWidget);
    expect(find.text('0123456789-long-run-id'), findsNothing);
    await tester.tap(_row('0123456789-long-run-id'));
    await tester.pumpAndSettle();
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
    expect(find.text('push · origin:refs/heads/main'), findsOneWidget);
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
    await tester.tap(find.text('Review and sign…'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Approve'));
    await tester.pumpAndSettle();
    expect(find.textContaining('Next waiting: '), findsOneWidget);
    expect(find.textContaining('Run nextwait'), findsOneWidget);
    expect(find.text('Recorded'), findsOneWidget, reason: 'the same Run stays');
    await tester.tap(find.text('Open it'));
    await tester.pumpAndSettle();
    expect(find.text('Recorded'), findsNothing);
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
}
