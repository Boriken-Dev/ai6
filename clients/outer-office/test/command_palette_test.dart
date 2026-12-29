import 'dart:convert';

import 'package:caney/shell.dart' show CommandPalette;
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/roster/roster_page.dart' show ConfigurationRecords;
import 'package:outer_office/shell/oo_search.dart' show focusTakesKeys;
import 'package:outer_office/widgets/in_terminal.dart';
import 'package:outer_office/widgets/oo_entity_hub.dart';

import 'shell_test.dart' show demoAt;

Future<void> openPalette(WidgetTester tester) async {
  await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
  await tester.sendKeyEvent(LogicalKeyboardKey.keyK);
  await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
  await tester.pumpAndSettle();
}

Future<void> query(WidgetTester tester, String text) async {
  await tester.enterText(find.byType(TextField).last, text);
  await tester.pumpAndSettle();
}

/// The row titled [text] in caney's palette: its title, which is the larger text (a detail line
/// may say the same).
Finder result(String text) => find.descendant(
  of: find.byType(CommandPalette),
  matching: find.byWidgetPredicate(
    (widget) =>
        widget is Text &&
        widget.data == text &&
        (widget.style?.fontSize ?? 0) >= 14,
  ),
);

void main() {
  keyTests();
  for (final size in [const Size(1400, 900), const Size(390, 844)]) {
    testWidgets('finds a page at ${size.width} px', (tester) async {
      await demoAt(tester, size);
      await openPalette(tester);
      await query(tester, 'sandboxes');
      expect(find.text('Pages'), findsOneWidget);
      await tester.tap(result('Sandboxes'));
      await tester.pumpAndSettle();
      expect(
        tester
            .widget<ConfigurationRecords>(find.byType(ConfigurationRecords))
            .kind,
        'sandboxes',
      );
    });
  }

  for (final (words, title) in [
    ('vault', 'Vault'),
    ('secrets', 'Vault'),
    ('passwords', 'Vault'),
    ('secret providers', 'Connections'),
  ]) {
    testWidgets('finds the Vault by "$words"', (tester) async {
      await demoAt(tester, const Size(1400, 900));
      await openPalette(tester);
      await query(tester, words);
      await tester.tap(result(title));
      await tester.pumpAndSettle();
      expect(
        tester
            .widget<ConfigurationRecords>(find.byType(ConfigurationRecords))
            .kind,
        title == 'Vault' ? 'secrets' : 'secret_providers',
      );
    });
  }

  testWidgets('finds a setting and opens its section', (tester) async {
    await demoAt(tester, const Size(1400, 900));
    await openPalette(tester);
    await query(tester, 'TLS');
    expect(find.text('Settings'), findsOneWidget);
    await tester.tap(result('TLS policy'));
    await tester.pumpAndSettle();
    expect(find.text('TLS policy'), findsWidgets);
    expect(find.text('No matches in the loaded board'), findsNothing);
  });

  testWidgets('finds the loaded entities by name and tracker key', (
    tester,
  ) async {
    final board = await demoAt(tester, const Size(1400, 900));
    await board.loadMissionIssues('G', 'mission-007');
    await openPalette(tester);
    for (final (text, title) in [
      ('operation g', 'Operation harbor'),
      ('demo#12', 'Mission flaky-login-test'),
      ('preview-run-021', 'Run preview-run-021'),
      ('station-control-01', 'Station station-control-01'),
      ('build-box', 'Theater build-box'),
      ('007', 'Agent 007'),
      ('charge of m', 'Charge of M'),
      ('old version', 'The release notes name an old version'),
    ]) {
      await query(tester, text);
      expect(find.text('Loaded entities'), findsOneWidget, reason: text);
      expect(result(title), findsOneWidget, reason: text);
    }
  });

  testWidgets('Enter on a Mission handle opens its hub', (tester) async {
    await demoAt(tester, const Size(1400, 900));
    await openPalette(tester);
    await query(tester, 'mission-021');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(
      find.descendant(
        of: find.byType(OoEntityHeader),
        matching: find.text('mission-021'),
      ),
      findsWidgets,
    );
  });

  testWidgets('> shows actions only and opens a placement preview', (
    tester,
  ) async {
    await demoAt(tester, const Size(1400, 900));
    await openPalette(tester);
    await query(tester, '>');
    expect(find.text('Actions'), findsOneWidget);
    for (final group in ['Pages', 'Settings', 'Loaded entities']) {
      expect(find.text(group), findsNothing);
    }
    for (final label in [
      'New Mission in Operation harbor',
      'Preview placement in Operation harbor',
      'Ask Moneypenny',
      'Switch theme',
      'Refresh',
    ]) {
      expect(result(label), findsOneWidget);
    }
    await tester.tap(result('Preview placement in Operation harbor'));
    await tester.pumpAndSettle();
    expect(find.text('PLACEMENT PREVIEW'), findsOneWidget);
  });

  testWidgets('only pages, settings and actions the account may use appear', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(1400, 900);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final board =
        MissionBoard(
            apiOrigin: Uri.parse('https://oo.example'),
            pollInterval: null,
            client: MockClient((_) async => http.Response('', 404)),
          )
          ..accessToken = 'test'
          ..loading = false
          ..userSession = const UserSessionSummary(
            personId: 'test',
            name: 'test',
            displayName: null,
            groups: [],
            expiresAt: 0,
            operations: [UserOperationAccess(operationId: 'G', actions: [])],
          );
    addTearDown(board.dispose);
    await tester.pumpWidget(
      OuterOfficeApp(board: board, desktopWindows: false),
    );
    await tester.pumpAndSettle();
    await openPalette(tester);
    await query(tester, 'TLS');
    expect(result('TLS policy'), findsNothing);
    await query(tester, 'system settings');
    expect(result('System settings'), findsNothing);
    await query(tester, '>');
    expect(result('Switch theme'), findsOneWidget);
    expect(result('Refresh'), findsOneWidget);
    expect(result('New Mission in Operation G'), findsNothing);
    expect(result('Preview placement in Operation G'), findsNothing);
    expect(result('Ask Moneypenny'), findsNothing);
  });

  testWidgets(
    'an Agent appears after the list is loaded and leaves on revocation',
    (tester) async {
      tester.view.physicalSize = const Size(1400, 900);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final requests = <String>[];
      final board =
          MissionBoard(
              apiOrigin: Uri.parse('https://oo.example'),
              pollInterval: null,
              client: MockClient((request) async {
                requests.add(request.url.path);
                if (request.url.path == '/v1/user/operations/demo/agents') {
                  return http.Response(
                    jsonEncode([
                      {'agent': 'Fable'},
                    ]),
                    200,
                  );
                }
                return http.Response('', 404);
              }),
            )
            ..accessToken = 'test'
            ..loading = false;
      addTearDown(board.dispose);
      UserSessionSummary access(List<String> actions) => UserSessionSummary(
        personId: 'test',
        name: 'test',
        displayName: null,
        groups: const [],
        expiresAt: 0,
        roster: const ['roster.read'],
        operations: [
          UserOperationAccess(
            operationId: 'demo',
            name: 'Cedar',
            actions: actions,
          ),
        ],
      );
      board.userSession = access(['agent.read']);
      await tester.pumpWidget(
        OuterOfficeApp(board: board, desktopWindows: false),
      );
      await tester.pumpAndSettle();
      await openPalette(tester);
      final before = requests.length;
      await query(tester, 'fable');
      expect(result('Agent Fable'), findsNothing);
      expect(requests, hasLength(before));
      await query(tester, 'demo');
      expect(result('Operation Cedar'), findsOneWidget);
      await query(tester, 'cedar');
      expect(result('Operation Cedar'), findsOneWidget);

      await board.loadAgents('demo');
      final loaded = requests.length;
      await query(tester, 'fable');
      expect(result('Agent Fable'), findsOneWidget);
      expect(requests, hasLength(loaded));

      board.userSession = access([]);
      await query(tester, 'agent fable');
      expect(result('Agent Fable'), findsNothing);
    },
  );
}

void keyTests() {
  testWidgets('Ctrl+K stays with a focused terminal and a text field', (
    tester,
  ) async {
    final terminalFocus = FocusNode();
    final fieldFocus = FocusNode();
    final plainFocus = FocusNode();
    addTearDown(terminalFocus.dispose);
    addTearDown(fieldFocus.dispose);
    addTearDown(plainFocus.dispose);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: Column(
            children: [
              SizedBox(
                height: 200,
                child: TerminalKeys(
                  child: Focus(
                    focusNode: terminalFocus,
                    child: const SizedBox.expand(),
                  ),
                ),
              ),
              TextField(focusNode: fieldFocus),
              Focus(focusNode: plainFocus, child: const SizedBox(height: 10)),
            ],
          ),
        ),
      ),
    );
    terminalFocus.requestFocus();
    await tester.pump();
    expect(focusTakesKeys(FocusManager.instance.primaryFocus), isTrue);
    fieldFocus.requestFocus();
    await tester.pump();
    expect(focusTakesKeys(FocusManager.instance.primaryFocus), isTrue);
    plainFocus.requestFocus();
    await tester.pump();
    expect(focusTakesKeys(FocusManager.instance.primaryFocus), isFalse);
    expect(focusTakesKeys(null), isFalse);
  });
}
