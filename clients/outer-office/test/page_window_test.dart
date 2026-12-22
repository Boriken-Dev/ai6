import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/page_window.dart';
import 'package:outer_office/assistant/pages.dart';
import 'package:outer_office/shell/stay_signed_in.dart';

final link = Uri.parse('https://example.test/page');

/// What a test's fake browser did: `document: url` for each window that opened a tab.
final opened = <String>[];

/// Documents whose window is gone, and those whose browser refuses a tab.
final gone = <Object>{};
final refused = <Object>{};
final system = <Uri>[];

void main() {
  setUp(() {
    opened.clear();
    system.clear();
    gone.clear();
    refused.clear();
    ActiveWindow.document = null;
    windowOpen = (document, url) {
      if (gone.contains(document)) return null;
      opened.add('$document: $url');
      return !refused.contains(document);
    };
    systemLaunch = (url) async {
      system.add(url);
      return true;
    };
  });

  /// The page and the chat's window, each a view with its own document.
  Future<void> show(WidgetTester tester) async {
    Widget view(String document) => Expanded(
      child: OoActivity(
        onActivity: () {},
        documentOf: (_) => document,
        child: Center(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              GestureDetector(
                key: ValueKey('click-$document'),
                behavior: HitTestBehavior.opaque,
                child: SizedBox(width: 100, height: 40, child: Text(document)),
              ),
              SizedBox(
                width: 100,
                child: TextField(key: ValueKey('field-$document')),
              ),
            ],
          ),
        ),
      ),
    );
    await tester.pumpWidget(
      MaterialApp(
        home: Material(
          child: Row(
            textDirection: TextDirection.ltr,
            children: [view('page'), view('window')],
          ),
        ),
      ),
    );
  }

  test('an address that is not a web one never reaches a window', () async {
    ActiveWindow.document = 'window';
    for (final address in ['javascript:alert(1)', 'data:text/html,x', 'x:y']) {
      await launchPage(Uri.parse(address));
    }
    expect(opened, isEmpty);
    expect(system, hasLength(3), reason: 'the launcher judges them');
    await launchPage(link);
    expect(opened, ['window: $link']);
  });

  testWidgets('a click in the chat\'s window opens the link through it', (
    tester,
  ) async {
    await show(tester);
    await tester.tap(find.byKey(const ValueKey('click-window')));
    expect(await launchPage(link), isTrue);
    expect(opened, ['window: $link']);
    expect(system, isEmpty);
  });

  testWidgets('a click in the page opens it through the page', (tester) async {
    await show(tester);
    await tester.tap(find.byKey(const ValueKey('click-window')));
    await tester.tap(find.byKey(const ValueKey('click-page')));
    await launchPage(link);
    expect(opened, ['page: $link']);
  });

  testWidgets('a key typed in the window is the window\'s', (tester) async {
    await show(tester);
    await tester.tap(find.byKey(const ValueKey('click-page')));
    await tester.tap(find.byKey(const ValueKey('field-window')));
    await tester.sendKeyEvent(LogicalKeyboardKey.keyA);
    await launchPage(link);
    expect(opened, ['window: $link']);
  });

  testWidgets('a window that was closed falls back to the system\'s launcher', (
    tester,
  ) async {
    await show(tester);
    await tester.tap(find.byKey(const ValueKey('click-window')));
    gone.add('window');
    expect(await launchPage(link), isTrue);
    expect(opened, isEmpty);
    expect(system, [link]);
  });

  testWidgets('a link fetched first still opens through the window clicked', (
    tester,
  ) async {
    await show(tester);
    await tester.tap(find.byKey(const ValueKey('click-window')));
    // The hand-off is asked for, and the link launches some seconds after the click.
    await tester.pump(const Duration(seconds: 3));
    await launchPage(link);
    expect(opened, ['window: $link']);
  });

  testWidgets('a refused tab shows the address with a copy button', (
    tester,
  ) async {
    refused.add('window');
    late BuildContext context;
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (c) {
            context = c;
            return const SizedBox();
          },
        ),
      ),
    );
    ActiveWindow.note('window');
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
    unawaited(openLink(context, link));
    await tester.pumpAndSettle();
    expect(find.text('The browser did not open the link'), findsOneWidget);
    expect(find.text('$link'), findsOneWidget);
    await tester.tap(find.text('Copy address'));
    await tester.pump();
    expect(copied, ['$link']);
    await tester.tap(find.text('Close'));
    await tester.pumpAndSettle();
    expect(find.text('Copy address'), findsNothing);
  });

  testWidgets('an opened tab says nothing', (tester) async {
    late BuildContext context;
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (c) {
            context = c;
            return const SizedBox();
          },
        ),
      ),
    );
    ActiveWindow.note('window');
    await openLink(context, link);
    await tester.pump();
    expect(find.text('Copy address'), findsNothing);
    expect(opened, ['window: $link']);
  });
}
