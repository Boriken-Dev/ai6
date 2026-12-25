import 'dart:ui' show Tristate;
import 'package:flutter/services.dart';
import 'package:flutter/semantics.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/widgets/oo_inline.dart';
import 'package:outer_office/widgets/oo_segments.dart';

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
    expect(spans[1].style?.fontFamily, 'monospace');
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
              builder: (context, set) => OoSegments<bool>(
                label: 'Show as',
                segments: const [
                  ButtonSegment(value: false, label: Text('Changes')),
                  ButtonSegment(value: true, label: Text('As configuration')),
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
