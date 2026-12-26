import 'package:flutter/foundation.dart' show defaultTargetPlatform;
import 'package:caney/shell.dart' show ShellWords;
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/pages.dart' show openLinkWhen;
import 'package:outer_office/shell/oo_notices.dart';
import 'package:outer_office/theme/oo_theme.dart';
import 'package:caney/command_line.dart' show CommandLine;
import 'package:outer_office/widgets/oo_copy.dart';
import 'package:outer_office/widgets/oo_entity_hub.dart';

/// Every copy asks the clipboard whether it holds the text. When it does not, the person is
/// told so where they look, the text stays on screen and is selected, and a value shown once is
/// in no notice.
void main() {
  /// A clipboard that [accept]s, or refuses the way a browser does.
  void clipboard(WidgetTester tester, {required bool accept}) {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'Clipboard.setData' && !accept) {
          throw PlatformException(code: 'refused');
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
  }

  Widget app(Widget home) => MaterialApp(
    theme: ooTheme(OoThemeId.classic),
    home: Scaffold(
      body: OoNoticeHost(main: true, child: Center(child: home)),
    ),
  );

  /// The text of every notice drawn, and what a screen reader hears of it.
  String noticed(WidgetTester tester) => [
    for (final text in tester.widgetList<Text>(find.byType(Text)))
      if (text.data?.startsWith('Not copied') ?? false) text.data,
  ].join('\n');

  void selected(WidgetTester tester, String text) {
    final field = tester.widget<TextField>(
      find.byKey(const ValueKey('selected-value')),
    );
    expect(field.controller!.text, text);
    expect(
      field.controller!.selection,
      TextSelection(baseOffset: 0, extentOffset: text.length),
    );
    expect(field.focusNode!.hasFocus, isTrue);
  }

  const secret = 'ai6_key_1234567890abcdef';

  group('a value shown once', () {
    testWidgets('copied: says so, with nothing of the value in it', (
      tester,
    ) async {
      clipboard(tester, accept: true);
      await tester.pumpWidget(
        app(
          const OoShownOnceDialog(
            title: 'Your new key',
            note: 'Shown once.',
            secret: secret,
            what: 'the key',
          ),
        ),
      );
      await tester.tap(find.text('Copy'));
      await tester.pump();
      expect(find.text('Copied the key'), findsOneWidget);
      expect(find.textContaining('Not copied'), findsNothing);
      expect(find.byKey(const ValueKey('selected-value')), findsNothing);
    });

    testWidgets('not copied: says so, leaves it on screen and selects it, and '
        'the notice does not hold it', (tester) async {
      clipboard(tester, accept: false);
      final semantics = tester.ensureSemantics();
      await tester.pumpWidget(
        app(
          const OoShownOnceDialog(
            title: 'Your new key',
            note: 'Shown once.',
            secret: secret,
            what: 'the key',
          ),
        ),
      );
      await tester.tap(find.text('Copy'));
      await tester.pumpAndSettle();
      expect(find.text('Copied the key'), findsNothing);
      expect(find.textContaining('Not copied: the key'), findsWidgets);
      expect(noticed(tester), isNot(contains(secret)));
      // The key is drawn once: in the selected field, in no notice.
      expect(find.textContaining(secret), findsOneWidget);
      selected(tester, secret);
      expect(
        tester
            .getSemantics(find.textContaining('Not copied: the key').first)
            .label,
        isNot(contains(secret)),
      );
      semantics.dispose();
    });

    testWidgets(
      'not copied: how to take it by hand is what the device can do',
      (tester) async {
        clipboard(tester, accept: false);
        await tester.pumpWidget(
          app(
            const OoShownOnceDialog(
              title: 'Your new key',
              note: 'Shown once.',
              secret: secret,
              what: 'the key',
            ),
          ),
        );
        await tester.tap(find.text('Copy'));
        await tester.pumpAndSettle();
        final said = noticed(tester);
        final touch =
            defaultTargetPlatform == TargetPlatform.android ||
            defaultTargetPlatform == TargetPlatform.iOS;
        expect(
          said.contains('press and hold it, then choose Copy'),
          touch,
          reason: said,
        );
        expect(said.contains('with the keyboard'), !touch, reason: said);
      },
      variant: TargetPlatformVariant.all(),
    );

    testWidgets('a copy that works afterwards puts the value back as it was', (
      tester,
    ) async {
      var accept = false;
      tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        (call) async {
          if (call.method == 'Clipboard.setData' && !accept) {
            throw PlatformException(code: 'refused');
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
      await tester.pumpWidget(
        app(
          const OoShownOnceDialog(
            title: 'Your new key',
            note: 'Shown once.',
            secret: secret,
            what: 'the key',
          ),
        ),
      );
      await tester.tap(find.text('Copy'));
      await tester.pumpAndSettle();
      expect(find.textContaining('It is selected'), findsWidgets);
      // A browser keeps a field it may fill in, its text included, after the dialog has closed.
      final field = find.byKey(const ValueKey('selected-value'));
      expect(tester.widget<TextField>(field).autofillHints, isNull);
      accept = true;
      await tester.tap(find.text('Copy'));
      await tester.pump();
      expect(find.byKey(const ValueKey('selected-value')), findsNothing);
      // The fault has passed, and nothing waits behind it.
      await tester.pumpAndSettle();
      expect(find.textContaining('Not copied'), findsNothing);
      expect(find.text('Copied the key'), findsOneWidget);
    });
  });

  testWidgets(
    'a login command that was not copied stays on screen and says so',
    (tester) async {
      clipboard(tester, accept: false);
      const command = 'ai6 pools add-login claude-team beta --handler claude';
      await tester.pumpWidget(app(const CommandLine(command)));
      await tester.tap(find.byIcon(Icons.copy));
      await tester.pumpAndSettle();
      expect(find.text(ShellWords().copied), findsNothing);
      expect(find.text(ShellWords().copyRefused), findsOneWidget);
      expect(
        find.bySemanticsLabel(command),
        findsOneWidget,
        reason: 'still there to select',
      );
    },
  );

  testWidgets('a page\'s address that was not copied stays on screen, '
      'selected', (tester) async {
    clipboard(tester, accept: false);
    final url = Uri.parse('https://example.invalid/page/abc');
    late BuildContext context;
    await tester.pumpWidget(
      app(
        Builder(
          builder: (c) {
            context = c;
            return const SizedBox();
          },
        ),
      ),
    );
    unawaited_(
      openLinkWhen(context, Future.value(url), launcher: (_, _) async => false),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('Copy address'));
    await tester.pumpAndSettle();
    expect(find.textContaining('Not copied: the address'), findsWidgets);
    selected(tester, url.toString());
  });

  testWidgets('an ID that was not copied is told in the notice, being no '
      'secret', (tester) async {
    clipboard(tester, accept: false);
    await tester.pumpWidget(
      app(
        const OoEntityHeader(
          breadcrumb: [OoCrumb('Stations')],
          title: 'Station hq',
          id: 'M-17',
        ),
      ),
    );
    await tester.tap(find.byKey(const ValueKey('hub-id')));
    await tester.pumpAndSettle();
    expect(find.textContaining('Not copied: the ID. It is M-17'), findsWidgets);
  });
}

void unawaited_(Future<void> future) {}
