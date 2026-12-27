import 'dart:ui' show Tristate;

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/theme/oo_code.dart';
import 'package:outer_office/widgets/oo_inline.dart';
import 'package:caney/shell.dart' show SegmentOption, SegmentedChoice;

void main() {
  test(
    'backtick pairs are code, a lone or empty backtick stays as written',
    () {
      expect(inlineParts('The `bw` program on `PATH`.'), [
        ('The ', false),
        ('bw', true),
        (' program on ', false),
        ('PATH', true),
        ('.', false),
      ]);
      expect(inlineParts('one ` alone'), [('one ` alone', false)]);
      expect(inlineParts('empty `` pair'), [('empty `` pair', false)]);
      expect(withoutBackticks('Set `a` or `b`'), 'Set a or b');
    },
  );

  testWidgets(
    'what another program wrote stays its own text, whatever it holds',
    (tester) async {
      for (final text in [
        'never closed `rm -rf and ` twice` and `',
        '`' * 20000,
        '${'`a` ' * 5000}${'x' * 20000}',
        '<b>bold</b> <script>alert(1)</script> [a](javascript:alert(1)) **b**',
        'code `\u202Etxt.exe\u202C` and \u200Fright to left\u200E, \u0000 and \u001B[31m',
        'line `one\ntwo` three\r\nfour',
      ]) {
        // Nothing is lost or added but the backticks that mark code.
        final parts = inlineParts(text);
        final written = [
          for (final (part, code) in parts) code ? '`$part`' : part,
        ].join();
        expect(written, text);
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(body: SingleChildScrollView(child: OoInline(text))),
          ),
        );
        expect(tester.takeException(), isNull);
        final drawn = tester.widget<Text>(find.byType(Text));
        final shown =
            drawn.data ??
            drawn.textSpan!.toPlainText(includeSemanticsLabels: false);
        expect(shown, withoutBackticks(text));
        // Plain words: no part of it is a link or anything else a person can press.
        drawn.textSpan?.visitChildren((span) {
          expect((span as TextSpan).recognizer, isNull);
          return true;
        });
      }
    },
  );

  testWidgets('code is drawn as code and a screen reader hears no backticks', (
    tester,
  ) async {
    final handle = tester.ensureSemantics();
    await tester.pumpWidget(
      const MaterialApp(home: Scaffold(body: OoInline('Needs `client_id`.'))),
    );
    final text = tester.widget<Text>(find.byType(Text));
    final spans = (text.textSpan! as TextSpan).children!.cast<TextSpan>();
    expect(spans[1].text, 'client_id');
    expect(spans[1].style?.fontFamily, ooCodeFamily);
    expect(find.bySemanticsLabel('Needs client_id.'), findsOneWidget);
    expect(find.bySemanticsLabel(RegExp('`')), findsNothing);
    handle.dispose();
  });

  testWidgets(
    'a segmented choice is named, chosen and reached by the keyboard',
    (tester) async {
      final handle = tester.ensureSemantics();
      var chosen = false;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StatefulBuilder(
              builder: (context, set) => SegmentedChoice<bool>(
                label: 'Show as',
                options: const [
                  SegmentOption(value: false, label: 'Changes'),
                  SegmentOption(value: true, label: 'As configuration'),
                ],
                selected: chosen,
                onChanged: (value) => set(() => chosen = value),
              ),
            ),
          ),
        ),
      );
      expect(find.bySemanticsLabel('Show as'), findsOneWidget);
      final first = tester.getSemantics(find.text('Changes'));
      expect(first.flagsCollection.isSelected, Tristate.isTrue);
      await tester.sendKeyEvent(LogicalKeyboardKey.tab);
      await tester.sendKeyEvent(LogicalKeyboardKey.tab);
      await tester.sendKeyEvent(LogicalKeyboardKey.space);
      await tester.pump();
      expect(chosen, isTrue);
      handle.dispose();
    },
  );
}
