import 'dart:async';
import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/terminal/run_terminal.dart';
import 'package:xterm2/xterm.dart';

void main() {
  test(
    'terminal output decoder keeps UTF-8 sequences split between chunks',
    () async {
      final decoded = await decodeTerminalOutput(
        Stream<List<int>>.fromIterable([
          [0xe2],
          [0x82, 0xac],
        ]),
      ).toList();

      expect(decoded, ['€']);
    },
  );

  testWidgets(
    'terminal is read-only unless the current view holds a write lease',
    (tester) async {
      final output = StreamController<List<int>>();
      addTearDown(output.close);

      await tester.pumpWidget(
        MaterialApp(
          home: SizedBox(
            width: 640,
            height: 400,
            child: RunTerminal(output: output.stream),
          ),
        ),
      );
      expect(
        tester.widget<TerminalView>(find.byType(TerminalView)).readOnly,
        isTrue,
      );

      await tester.pumpWidget(
        MaterialApp(
          home: SizedBox(
            width: 640,
            height: 400,
            child: RunTerminal(
              output: output.stream,
              onInput: (_) {},
              writeLeaseHeld: true,
            ),
          ),
        ),
      );
      expect(
        tester.widget<TerminalView>(find.byType(TerminalView)).readOnly,
        isFalse,
      );
    },
  );

  group('the terminal\'s handlers are the app\'s own', () {
    /// A focused terminal whose lease is held, on a clipboard that holds a text: what goes to the
    /// Run, the sizes it is told, and what the clipboard holds.
    Future<
      ({
        void Function(String) prints,
        List<String> sent,
        List<(int, int)> sizes,
        String? Function() clipboard,
        Terminal terminal,
      })
    >
    held(WidgetTester tester) async {
      String? clipboard = 'the person\'s own words';
      final messenger = tester.binding.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
        if (call.method == 'Clipboard.setData') {
          clipboard = (call.arguments as Map)['text'] as String?;
        }
        if (call.method == 'Clipboard.getData') return {'text': clipboard};
        return null;
      });
      addTearDown(
        () => messenger.setMockMethodCallHandler(SystemChannels.platform, null),
      );
      final output = StreamController<List<int>>();
      addTearDown(output.close);
      final sent = <String>[];
      final sizes = <(int, int)>[];
      await tester.pumpWidget(
        MaterialApp(
          home: SizedBox(
            width: 640,
            height: 400,
            child: RunTerminal(
              output: output.stream,
              onInput: (bytes) => sent.add(utf8.decode(bytes)),
              onResize: (columns, rows) => sizes.add((columns, rows)),
              writeLeaseHeld: true,
            ),
          ),
        ),
      );
      final view = find.byType(TerminalView);
      await tester.tap(view);
      await tester.pumpAndSettle();
      expect(FocusManager.instance.primaryFocus?.context, isNotNull);
      sent.clear();
      sizes.clear();
      return (
        prints: (text) => output.add(utf8.encode(text)),
        sent: sent,
        sizes: sizes,
        clipboard: () => clipboard,
        terminal: tester.widget<TerminalView>(view).terminal,
      );
    }

    testWidgets('its clipboard', (tester) async {
      final run = await held(tester);
      final text = base64.encode(utf8.encode('words of the Run'));
      for (final selector in ['c', 'p', 's', '']) {
        for (final end in ['\x07', '\x1b\\']) {
          run.prints('\x1b]52;$selector;?$end');
          run.prints('\x1b]52;$selector;$text$end');
        }
      }
      run.prints(
        '\x1b]1337;CopyToClipboard=general\x07words\x1b]1337;EndCopy\x07',
      );
      run.prints('\x1b]5522;type=read;Lg==\x1b\\');
      await tester.pumpAndSettle();
      expect(run.sent, isEmpty);
      expect(run.clipboard(), 'the person\'s own words');
    });

    testWidgets('its size', (tester) async {
      final run = await held(tester);
      final size = (run.terminal.viewWidth, run.terminal.viewHeight);
      for (final asked in [
        '\x1b[8;50000;50000t',
        '\x1b[132\$|',
        '\x1b[72t',
        '\x1b[?40h\x1b[?3h',
      ]) {
        run.prints(asked);
      }
      run
        ..prints('\x1b[8;600')
        ..prints('00;60000t');
      await tester.pumpAndSettle();
      expect((run.terminal.viewWidth, run.terminal.viewHeight), size);
      expect(run.sizes, isEmpty);
      run.terminal.resize(90000, 90000);
      expect(
        (run.terminal.viewWidth, run.terminal.viewHeight),
        (RunTerminalModel.mostCells, RunTerminalModel.mostCells),
      );
    });

    test('its reports', () {
      // What each request gives; empty where nothing goes out.
      const reports = {
        '\x1b[c': '\x1b[?6c',
        '\x1b[>c': '\x1b[>0;50400;1c',
        '\x1b[=c': '',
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
        '\x1b[?2048h': '\x1b[48;24;80;0;0t',
        '\x1b[14t': '\x1b[4;0;0t',
        // xterm2 5.6 says nothing before a cell has a size.
        '\x1b[16t': '',
        '\x1b[18t': '\x1b[8;24;80t',
        '\x1b[21t': '',
        '\x1b[?25\$p': '\x1b[?25;1\$y',
        '\x1b[4\$p': '\x1b[4;2\$y',
        '\x1b[?u': '\x1b[?0u',
        '\x1b[>q': '',
        '\x1bP\$qm\x1b\\': '',
        '\x1bP+q544e\x1b\\': '',
        '\x1b]4;1;?\x07': '\x1b]4;1;rgb:1111/2222/3333\x1b\\',
        '\x1b]5;0;?\x07': '\x1b]5;0;rgb:1111/2222/3333\x1b\\',
        '\x1b]10;?\x07': '\x1b]10;rgb:1111/2222/3333\x1b\\',
        '\x1b]11;?\x1b\\': '\x1b]11;rgb:1111/2222/3333\x1b\\',
        '\x1b]12;?\x07': '\x1b]12;rgb:1111/2222/3333\x1b\\',
        '\x1b[1\$w': '',
        '\x1b[2\$w': '',
        '\x1b[1\$u': '',
        '\x1b["v': '',
        '\x1b[1;1;1;1;1;1*y': '',
        '\x1b]1337;ReportCellSize\x07': '',
        '\x1b[&u': '',
        '\x1bP0!uy\r\x1b\\\x1b[&u': '',
        '\x05': '',
      };
      for (final MapEntry(key: request, value: report) in reports.entries) {
        final sent = <String>[];
        RunTerminalModel(onOutput: sent.add)
          ..onColorQuery = ((_, _) => 0x112233)
          ..onColorSchemeQuery = (() => TerminalColorScheme.dark)
          ..onEnquiry = (() => 'words')
          ..write(request);
        expect(sent.join(), report, reason: jsonEncode(request));
      }
    });

    testWidgets('its keyboard and mouse stay the person\'s', (tester) async {
      final run = await held(tester);
      run.prints('\x1b[2h\x1b[?1000h\x1b[?1006h\x1b[?2004h');
      await tester.pumpAndSettle();
      expect(run.sent, isEmpty);
      run.terminal
        ..keyInput(TerminalKey.enter)
        ..textInput('ls')
        ..paste('two\nlines')
        ..mouseInput(
          TerminalMouseButton.left,
          TerminalMouseButtonState.down,
          const CellOffset(2, 3),
        );
      expect(run.sent, [
        '\r',
        'ls',
        '\x1b[200~two\nlines\x1b[201~',
        '\x1b[<0;3;4M',
      ]);
    });

    testWidgets('its drawing goes on', (tester) async {
      final run = await held(tester);
      final time = Stopwatch()..start();
      run.prints('a${'\x1b[99999999b' * 200}');
      await tester.pumpAndSettle();
      expect(time.elapsed, lessThan(const Duration(seconds: 20)));
      expect(find.textContaining('could not be drawn'), findsNothing);
      run.prints('\x1b[${'9' * 40}L');
      await tester.pumpAndSettle();
      expect(
        find.text('Some of the output could not be drawn.'),
        findsOneWidget,
      );
      run.prints('\x1b[5n');
      await tester.pumpAndSettle();
      expect(run.sent, ['\x1b[0n']);
    });

    testWidgets('its title', (tester) async {
      final run = await held(tester);
      final name = base64.encode(utf8.encode('terminalWindowName'));
      run
        ..prints('\x1b]2;words of the Run\x07\x1b[21t')
        ..prints('\x1b[2')
        ..prints('1t')
        ..prints('\x1b]1337;ReportVariable=$name\x07');
      await tester.pumpAndSettle();
      expect(run.sent, isEmpty);
      // A program still learns where its cursor is.
      run.prints('\x1b[6n');
      await tester.pumpAndSettle();
      expect(run.sent.single, matches(RegExp(r'^\x1b\[\d+;\d+R$')));
    });
  });

  testWidgets('terminal reports a normally closed stream', (tester) async {
    final output = StreamController<List<int>>();
    await tester.pumpWidget(
      MaterialApp(
        home: SizedBox(
          width: 640,
          height: 400,
          child: RunTerminal(output: output.stream),
        ),
      ),
    );

    await output.close();
    await tester.pump();

    expect(find.text('Terminal stream ended.'), findsOneWidget);
  });

  testWidgets('terminal distinguishes stream errors from normal completion', (
    tester,
  ) async {
    final output = StreamController<List<int>>();
    await tester.pumpWidget(
      MaterialApp(
        home: SizedBox(
          width: 640,
          height: 400,
          child: RunTerminal(output: output.stream),
        ),
      ),
    );

    output.addError(StateError('connection lost'));
    await output.close();
    await tester.pump();

    expect(find.text('Terminal stream disconnected.'), findsOneWidget);
  });
}
