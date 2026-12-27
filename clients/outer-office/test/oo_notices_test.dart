import 'package:caney/shell.dart' show NoticeAction, NoticeKind;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/shell/oo_notices.dart';
import 'package:outer_office/theme/oo_theme.dart';

import 'shell_test.dart' show demoAt;

late OoNotice _begun;

Widget _app({required bool second}) => MaterialApp(
  theme: ooTheme(OoThemeId.classic),
  home: Scaffold(
    body: OoNoticeHost(
      main: true,
      child: Column(
        children: [
          Builder(
            builder: (context) => TextButton(
              onPressed: () => OoNotice.of(context).show('main says'),
              child: const Text('main'),
            ),
          ),
          if (second)
            Expanded(
              child: OoNoticeHost(
                child: Builder(
                  builder: (context) {
                    _begun = OoNotice.of(context);
                    return TextButton(
                      onPressed: () => OoNotice.of(context).error('it broke'),
                      child: const Text('second'),
                    );
                  },
                ),
              ),
            ),
        ],
      ),
    ),
  ),
);

void main() {
  appTests();
  for (final (width, beside) in [(800.0, true), (260.0, false)]) {
    testWidgets(
      'a notice\'s action is on the line of its text where it fits ($width px)',
      (tester) async {
        tester.view.physicalSize = Size(width, 600);
        tester.view.devicePixelRatio = 1;
        addTearDown(tester.view.reset);
        var done = 0;
        await tester.pumpWidget(
          MaterialApp(
            theme: ooTheme(OoThemeId.classic),
            home: Scaffold(
              body: OoNoticeHost(
                main: true,
                child: Builder(
                  builder: (context) => TextButton(
                    onPressed: () => OoNotice.of(context).show(
                      'Saved',
                      action: NoticeAction(
                        label: 'Undo',
                        onPressed: () => done++,
                      ),
                    ),
                    child: const Text('save'),
                  ),
                ),
              ),
            ),
          ),
        );
        await tester.tap(find.text('save'));
        await tester.pump();
        final text = tester.getRect(find.text('Saved'));
        final action = tester.getRect(find.text('Undo'));
        expect(
          action.center.dy < text.bottom,
          beside,
          reason: 'on the line, or under it',
        );
        await tester.tap(find.text('Undo'));
        await tester.pump();
        expect(done, 1);
      },
    );
  }

  testWidgets('a notice is shown by caney and goes by itself', (tester) async {
    await tester.pumpWidget(_app(second: false));
    await tester.tap(find.text('main'));
    await tester.pump();
    expect(find.text('main says'), findsOneWidget);
    expect(find.byType(SnackBar), findsNothing);
    await tester.pump(const Duration(seconds: 6));
    await tester.pumpAndSettle();
    expect(find.text('main says'), findsNothing);
  });

  testWidgets('a notice shows code without its backticks', (tester) async {
    await tester.pumpWidget(
      MaterialApp(
        theme: ooTheme(OoThemeId.classic),
        home: Scaffold(
          body: OoNoticeHost(
            main: true,
            child: Builder(
              builder: (context) => TextButton(
                onPressed: () =>
                    OoNotice.of(context).error('Unknown key `wait`.'),
                child: const Text('go'),
              ),
            ),
          ),
        ),
      ),
    );
    await tester.tap(find.text('go'));
    await tester.pump();
    expect(find.text('Unknown key wait.'), findsOneWidget);
    expect(find.textContaining('`'), findsNothing);
  });

  testWidgets('an error stays until it is dismissed', (tester) async {
    await tester.pumpWidget(_app(second: true));
    await tester.tap(find.text('second'));
    await tester.pump();
    await tester.pump(const Duration(minutes: 5));
    expect(find.textContaining('it broke'), findsOneWidget);
    await tester.tap(find.byIcon(Icons.close));
    await tester.pumpAndSettle();
    expect(find.textContaining('it broke'), findsNothing);
  });

  testWidgets('a notice begun in a window that has closed goes to the main '
      'window', (tester) async {
    await tester.pumpWidget(_app(second: true));
    final begun = _begun;
    await tester.pumpWidget(_app(second: false));
    begun.show('after the await', kind: NoticeKind.warning);
    await tester.pump();
    expect(find.textContaining('after the await'), findsOneWidget);
    await tester.pump(const Duration(seconds: 6));
    await tester.pumpAndSettle();
  });
}

void appTests() {
  testWidgets('the app says it copied a link through caney\'s notices', (
    tester,
  ) async {
    await demoAt(tester, const Size(1400, 900));
    await tester.tap(find.byTooltip('Copy link to this page'));
    // The clipboard answers outside the test's fake clock, and the notice can need more than
    // one turn of the real one: a loaded machine takes longer than any one delay.
    for (var turn = 0; turn < 200; turn++) {
      if (find.textContaining('Copied https://').evaluate().isNotEmpty) break;
      await tester.runAsync(
        () => Future<void>.delayed(const Duration(milliseconds: 10)),
      );
      await tester.pump();
    }
    expect(find.textContaining('Copied https://'), findsOneWidget);
    expect(find.byType(SnackBar), findsNothing);
    await tester.pump(const Duration(seconds: 6));
    await tester.pumpAndSettle();
    expect(find.textContaining('Copied https://'), findsNothing);
  });
}
