import 'dart:async';
import 'dart:convert';

import 'package:caney/terminal.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/chat_layout.dart' show isChatChord;
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/settings/oo_config.dart';
import 'package:outer_office/terminal/open_runs.dart';
import 'package:outer_office/terminal/run_terminal.dart';
import 'package:outer_office/theme/oo_code.dart';

import 'looks.dart';

/// A terminal of 640 by 400 over a stream the test prints into, focused: what went to the Run, the
/// sizes it was told and what the clipboard holds.
class _Held {
  _Held(this.tester);

  final WidgetTester tester;
  final output = StreamController<List<int>>();
  final sent = <String>[];
  final sizes = <(int, int)>[];
  String? clipboard = 'the person\'s own words';
  late final RunTerminalSession session;

  TerminalScreen get screen => session.screen;

  Future<void> prints(String text) async {
    output.add(utf8.encode(text));
    await tester.pumpAndSettle();
  }

  static Future<_Held> open(
    WidgetTester tester, {
    bool lease = true,
    ValueChanged<double>? onFontSize,
    bool Function(KeyEvent)? leaves,
    Widget Function(Widget terminal)? around,
  }) async {
    final held = _Held(tester);
    final messenger = tester.binding.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
      if (call.method == 'Clipboard.setData') {
        held.clipboard = (call.arguments as Map)['text'] as String?;
      }
      if (call.method == 'Clipboard.getData') return {'text': held.clipboard};
      return null;
    });
    addTearDown(
      () => messenger.setMockMethodCallHandler(SystemChannels.platform, null),
    );
    await tester.runAsync(loadCodeFont);
    held.session = RunTerminalSession(
      output: held.output.stream,
      onInput: (bytes) => held.sent.add(utf8.decode(bytes)),
      onSize: (columns, rows) => held.sizes.add((columns, rows)),
    );
    addTearDown(held.session.dispose);
    // Not awaited: a stream whose listener left after an error never says it is closed.
    addTearDown(() => unawaited(held.output.close()));
    held.session.writeLease = lease;
    Widget terminal = SizedBox(
      width: 640,
      height: 400,
      child: RunTerminal(
        held.session,
        label: 'Terminal of Mission m-1, Run r-1',
        onFontSize: onFontSize,
        leaves: leaves,
      ),
    );
    if (around != null) terminal = around(terminal);
    await tester.pumpWidget(
      MaterialApp(
        theme: ooTheme(OoSide.officeDark),
        home: Scaffold(body: terminal),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byType(TerminalScreenView));
    await tester.pumpAndSettle();
    held.sent.clear();
    return held;
  }
}

void main() {
  testWidgets('output keeps UTF-8 sequences split between chunks', (
    tester,
  ) async {
    final run = await _Held.open(tester);
    run.output
      ..add([0xe2])
      ..add([0x82, 0xac]);
    await tester.pumpAndSettle();
    expect(run.screen.text(), '€');
  });

  testWidgets('terminal is read-only unless its view holds a write lease', (
    tester,
  ) async {
    final unasked = RunTerminalSession(
      output: const Stream.empty(),
      onInput: (_) {},
    );
    addTearDown(unasked.dispose);
    expect(
      unasked.screen.takesInput,
      isFalse,
      reason: 'looking on until a lease is held',
    );
    final run = await _Held.open(tester, lease: false);
    expect(run.screen.takesInput, isFalse);
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await run.prints('\x1b[6n');
    expect(run.sent, isEmpty);
    expect(run.sizes, isEmpty, reason: 'who looks on sizes nothing');

    run.session.writeLease = true;
    await tester.pumpAndSettle();
    expect(run.sizes, [
      (run.screen.columns, run.screen.rows),
    ], reason: 'the program is told the size as the lease is taken');
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    expect(run.sent, ['\r']);

    run.sent.clear();
    run.session.writeLease = false;
    expect(run.screen.takesInput, isFalse);
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    run.screen.paste('ls');
    expect(run.sent, isEmpty);
  });

  testWidgets('a lease with nothing to send to takes no input', (tester) async {
    await tester.runAsync(loadCodeFont);
    const output = Stream<List<int>>.empty();
    final session = RunTerminalSession(output: output);
    addTearDown(session.dispose);
    session.writeLease = true;
    expect(session.screen.takesInput, isFalse);
  });

  testWidgets('who looks on draws the program\'s size, who types sizes it', (
    tester,
  ) async {
    final run = await _Held.open(tester, lease: false);
    final own = (columns: run.screen.columns, rows: run.screen.rows);
    ({int columns, int rows}) drawn() =>
        (columns: run.screen.columns, rows: run.screen.rows);
    run.session.programSize = (columns: 132, rows: 50);
    await tester.pumpAndSettle();
    expect(drawn(), (columns: 132, rows: 50));

    run.session.writeLease = true;
    await tester.pumpAndSettle();
    expect(drawn(), own);
    expect(run.sizes, [
      (own.columns, own.rows),
    ], reason: 'the program takes the writer\'s size');

    // That size comes back from the gateway.
    run.session.programSize = own;
    expect(run.screen.fixedSize, isNull);
    run.session.writeLease = false;
    await tester.pumpAndSettle();
    expect(run.screen.fixedSize, own);
    expect(run.sizes, hasLength(1));
  });

  group('the terminal\'s handlers are the app\'s own', () {
    testWidgets('its clipboard', (tester) async {
      final run = await _Held.open(tester);
      final text = base64.encode(utf8.encode('words of the Run'));
      for (final selector in ['c', 'p', 's', '']) {
        for (final end in ['\x07', '\x1b\\']) {
          await run.prints('\x1b]52;$selector;?$end');
          await run.prints('\x1b]52;$selector;$text$end');
        }
      }
      await run.prints(
        '\x1b]1337;CopyToClipboard=general\x07words\x1b]1337;EndCopy\x07',
      );
      await run.prints('\x1b]5522;type=read;Lg==\x1b\\');
      expect(run.sent, isEmpty);
      expect(run.clipboard, 'the person\'s own words');
      expect(
        find.textContaining('words of the Run', findRichText: true),
        findsNothing,
        reason: 'a Run is not offered to the person to copy either',
      );
      // Nothing is asked: a press on the terminal is the program's.
      expect(find.text('Copy'), findsNothing);
    });

    testWidgets('its size', (tester) async {
      final run = await _Held.open(tester);
      final size = (run.screen.columns, run.screen.rows);
      run.sizes.clear();
      for (final asked in [
        '\x1b[8;50000;50000t',
        '\x1b[132\$|',
        '\x1b[72t',
        '\x1b[?40h\x1b[?3h',
      ]) {
        await run.prints(asked);
      }
      await run.prints('\x1b[8;600');
      await run.prints('00;60000t');
      expect((run.screen.columns, run.screen.rows), size);
      expect(run.sizes, isEmpty);
      run.screen.fixedSize = (columns: 90000, rows: 90000);
      expect((run.screen.columns, run.screen.rows), (1000, 1000));
    });

    testWidgets('its reports', (tester) async {
      // What each request gives; empty where nothing goes out.
      const reports = {
        '\x1b[c': '\x1b[?6c',
        '\x1b[>c': '\x1b[>0;50400;1c',
        // Fixed forms of the shared terminal's own, like every answer here.
        '\x1b[=c': '\x1bP!|00000000\x1b\\',
        '\x1b[5n': '\x1b[0n',
        '\x1b[6n': '\x1b[1;1R',
        '\x1b[?6n': '\x1b[?1;1;1R',
        '\x1b[?15n': '\x1b[?13n',
        '\x1b[?25n': '\x1b[?23n',
        '\x1b[?26n': '\x1b[?27;1;0;1n',
        '\x1b[?55n': '\x1b[?53n',
        '\x1b[?56n': '\x1b[?57;0n',
        '\x1b[?62n': '',
        '\x1b[?63;7n': '',
        '\x1b[?75n': '\x1b[?70n',
        '\x1b[?85n': '\x1b[?83n',
        '\x1b[?996n': '\x1b[?997;1n',
        '\x1b[?2031h': '\x1b[?997;1n',
        '\x1b[?2048h': '\x1b[48;24;80;384;640t',
        '\x1b[14t': '\x1b[4;384;640t',
        '\x1b[16t': '\x1b[6;16;8t',
        '\x1b[18t': '\x1b[8;24;80t',
        '\x1b[21t': '',
        '\x1b[?25\$p': '\x1b[?25;1\$y',
        '\x1b[4\$p': '\x1b[4;2\$y',
        '\x1b[?u': '\x1b[?0u',
        '\x1b[>q': '\x1bP>|xterm2 5.4.0\x1b\\',
        '\x1bP\$qm\x1b\\': '\x1bP1\$r0m\x1b\\',
        '\x1bP+q544e\x1b\\': '\x1bP1+r544E=787465726D2D323536636F6C6F72\x1b\\',
        '\x1b]4;1;?\x07': '\x1b]4;1;rgb:d8d8/5959/5c5c\x1b\\',
        '\x1b]5;0;?\x07': '',
        '\x1b]10;?\x07': '\x1b]10;rgb:f1f1/e9e9/d8d8\x1b\\',
        '\x1b]11;?\x1b\\': '\x1b]11;rgb:0707/1111/1b1b\x1b\\',
        '\x1b]12;?\x07': '\x1b]12;rgb:d6d6/a9a9/5858\x1b\\',
        '\x1b[1\$w': '',
        '\x1b[2\$w': '',
        '\x1b[1\$u': '',
        '\x1b["v': '',
        '\x1b[1;1;1;1;1;1*y': '',
        '\x1b]1337;ReportCellSize\x07': '\x1b]1337;ReportCellSize=16;8\x1b\\',
        '\x1b[&u': '',
        '\x1bP0!uy\r\x1b\\\x1b[&u': '',
        '\x05': '',
      };
      final run = await _Held.open(tester);
      final answered = <String, String>{};
      for (final request in reports.keys) {
        // Each request at a screen as it was at first.
        await run.prints('\x1bc');
        run.sent.clear();
        await run.prints(request);
        answered[request] = run.sent.join();
      }
      expect({
        for (final MapEntry(key: request, value: report) in answered.entries)
          if (report != reports[request])
            jsonEncode(request): jsonEncode(report),
      }, isEmpty);
    });

    testWidgets('its keyboard and mouse stay the person\'s', (tester) async {
      final run = await _Held.open(tester);
      await run.prints('\x1b[2h\x1b[?1000h\x1b[?1006h\x1b[?2004h');
      expect(run.sent, isEmpty);
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyL, character: 'l');
      await tester.sendKeyEvent(LogicalKeyboardKey.keyS, character: 's');
      run.screen.paste('two\nlines');
      expect(run.sent, ['\r', 'l', 's', '\x1b[200~two\rlines\x1b[201~']);
      run.sent.clear();
      await tester.tapAt(tester.getCenter(find.byType(TerminalScreenView)));
      await tester.pumpAndSettle();
      expect(run.sent, isNotEmpty);
      expect(run.sent.first, startsWith('\x1b[<0;'));
    });

    testWidgets('its drawing goes on', (tester) async {
      final run = await _Held.open(tester);
      final time = Stopwatch()..start();
      await run.prints('a${'\x1b[99999999b' * 200}');
      expect(time.elapsed, lessThan(const Duration(seconds: 20)));
      await run.prints('\x1b[${'9' * 40}L');
      expect(tester.takeException(), isNull);
      await run.prints('\x1b[5n');
      expect(run.sent, ['\x1b[0n']);
    });

    testWidgets('its title', (tester) async {
      final run = await _Held.open(tester);
      final name = base64.encode(utf8.encode('terminalWindowName'));
      await run.prints('\x1b]2;words of the Run\x07\x1b[21t');
      await run.prints('\x1b[2');
      await run.prints('1t');
      await run.prints('\x1b]1337;ReportVariable=$name\x07');
      expect(run.sent, isEmpty);
      // A program still learns where its cursor is.
      await run.prints('\x1b[6n');
      expect(run.sent.single, matches(RegExp(r'^\x1b\[\d+;\d+R$')));
    });
  });

  testWidgets('a gap drops the half sequence before it', (tester) async {
    final run = await _Held.open(tester);
    await run.prints('before\r\n\x1b]0;a title cut off');
    run.session.gap();
    await run.prints('after');
    expect(run.screen.text(), 'before\nafter');
  });

  testWidgets('terminal reports a normally closed stream', (tester) async {
    final run = await _Held.open(tester);
    await run.prints('last words');
    await run.output.close();
    await tester.pumpAndSettle();
    expect(find.text('Terminal stream ended.'), findsOneWidget);
    expect(run.screen.takesInput, isFalse);
    run.session.writeLease = true;
    expect(run.screen.takesInput, isFalse, reason: 'there is no program now');
    expect(run.screen.text(), 'last words');
  });

  testWidgets('terminal distinguishes stream errors from normal completion', (
    tester,
  ) async {
    final run = await _Held.open(tester);
    run.output.addError(StateError('connection lost'));
    await tester.pumpAndSettle();
    expect(find.text('Terminal stream disconnected.'), findsOneWidget);
  });

  testWidgets('its colours and font are the theme\'s', (tester) async {
    await _Held.open(tester);
    final look = TerminalLook.of(
      tester.element(find.byType(TerminalScreenView)),
    );
    final tokens = OoSide.officeDark.tokens;
    expect(look.fontFamily, ooCodeFamily);
    expect(look.background, tokens.bg);
    expect(look.foreground, tokens.text);
    expect(look.colors[1], tokens.danger);
  });

  for (final theme in OoSide.values) {
    test('${theme.label}: the terminal\'s colours read on its ground', () {
      final data = ooTheme(theme);
      final look = terminalLook(data.extension<TerminalLook>()!, theme.tokens);
      double contrast(Color color) {
        final a = color.computeLuminance(),
            b = look.background.computeLuminance();
        return (a > b ? a + 0.05 : b + 0.05) / (a > b ? b + 0.05 : a + 0.05);
      }

      expect(contrast(look.foreground), greaterThan(4.5));
      expect(contrast(look.cursor), greaterThan(3));
      // Black on a dark ground and white on a light one are the ground's own.
      for (final at in [1, 2, 3, 4, 5, 6]) {
        expect(contrast(look.colors[at]), greaterThan(3), reason: 'colour $at');
      }
    });
  }

  testWidgets('the size of its text is the person\'s to change', (
    tester,
  ) async {
    final sizes = <double>[];
    final run = await _Held.open(tester, onFontSize: sizes.add);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.equal);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    expect(sizes, [14]);
    expect(run.sent, isEmpty);
  });

  testWidgets('the chat\'s chord is the app\'s, not the program\'s', (
    tester,
  ) async {
    final heard = <LogicalKeyboardKey>[];
    final run = await _Held.open(
      tester,
      leaves: isChatChord,
      around: (terminal) => Focus(
        onKeyEvent: (_, event) {
          if (event is KeyDownEvent) heard.add(event.logicalKey);
          return KeyEventResult.ignored;
        },
        child: terminal,
      ),
    );
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
    heard.clear();
    // A browser gives the chord the key's own character.
    await tester.sendKeyEvent(LogicalKeyboardKey.keyI, character: 'i');
    await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    expect(heard, contains(LogicalKeyboardKey.keyI));
    expect(run.sent, isEmpty);
    // Ctrl+K is the shell's, to kill a line.
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyK);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    expect(run.sent, ['\x0b']);
  }, variant: TargetPlatformVariant.only(TargetPlatform.linux));

  test(
    'the size chosen for the text is kept with the person\'s settings',
    () async {
      final saved = <Object?>[];
      final board = MissionBoard(
        apiOrigin: Uri.parse('https://oo.example'),
        pollInterval: null,
        deploymentConfig: OoConfig.parse(''),
        client: MockClient((request) async {
          if (request.url.path != '/v1/user/oo-preferences') {
            return http.Response('', 404);
          }
          if (request.method == 'PUT') saved.add(jsonDecode(request.body));
          return http.Response(
            jsonEncode({'settings': saved.lastOrNull}),
            200,
            headers: {'etag': '"1"'},
          );
        }),
      );
      addTearDown(board.dispose);
      board.accessToken = 'token';
      expect(board.terminalFontSize, 13);
      board.setTerminalFontSize(15);
      expect(board.terminalFontSize, 15);
      await pumpEventQueue(times: 200);
      expect(board.appearanceError, isNull);
      expect(saved, [
        {
          'terminal': {'font_size': 15},
        },
      ]);
    },
  );

  test('a Run is on a Windows console when its host is known to be one', () {
    final board = MissionBoard(
      apiOrigin: Uri.parse('https://oo.example'),
      pollInterval: null,
    );
    addTearDown(board.dispose);
    const run = RunSummary(
      operationId: 'G',
      missionId: 'mission-007',
      runId: 'r1',
      state: 'working',
      sequence: 0,
    );
    MissionBriefSummary brief({String? mode}) => MissionBriefSummary(
      operationId: 'G',
      missionId: 'mission-007',
      prompt: '',
      agentId: '007',
      roleId: 'field',
      handlerProvider: 'handler',
      terminalProvider: 'pty',
      workingDirectory: '/',
      model: 'model',
      effort: 'low',
      environmentKeys: const [],
      stationId: 'station',
      theaterId: 'vm',
      mode: mode,
    );
    expect(windowsHostOf(board, run), isFalse, reason: 'nothing is known');
    board.stationBoard = const StationBoardSummary(
      headquartersStation: null,
      stations: [
        StationSummary(
          stationId: 'station',
          healthy: true,
          headquarters: true,
          seen: 0,
          roles: [],
          running: 1,
          capacity: 4,
          operations: [],
          theaters: [
            TheaterSummary(
              id: 'here',
              access: 'local',
              capabilities: TheaterCapabilities(os: 'linux'),
            ),
            TheaterSummary(
              id: 'vm',
              access: 'ssh',
              capabilities: TheaterCapabilities(os: 'windows'),
            ),
          ],
        ),
      ],
    );
    board.missionBriefs = [brief()];
    expect(windowsHostOf(board, run), isTrue);
    board.missionBriefs = [brief(mode: 'remote-hands')];
    expect(
      windowsHostOf(board, run),
      isFalse,
      reason: 'the program runs on the Station\'s host',
    );
  });
}
