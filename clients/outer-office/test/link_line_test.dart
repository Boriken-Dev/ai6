import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/shell/oo_link.dart';

void main() {
  testWidgets('a line that wraps breaks after a separator, never before it', (
    tester,
  ) async {
    // The test font is 14 px a character here: a word is 112, so 145 holds it with " ·" (28)
    // and not with " · " (42).
    await tester.pumpWidget(
      const MaterialApp(
        home: Material(
          child: Center(
            child: SizedBox(
              width: 145,
              child: OoLinkLine([
                ('aaaaaaaa', null),
                ('bbbbbbbb', null),
                ('cccccccc', null),
              ], style: TextStyle(fontSize: 14, letterSpacing: 0)),
            ),
          ),
        ),
      ),
    );
    final left = tester.getTopLeft(find.byType(OoLinkLine)).dx;
    final separators = find.textContaining('·');
    expect(separators, findsNWidgets(2), reason: 'none after the last word');
    for (final (index, word) in ['aaaaaaaa', 'bbbbbbbb'].indexed) {
      final separator = separators.at(index);
      expect(tester.getTopLeft(separator).dx, greaterThan(left));
      expect(
        tester.getCenter(separator).dy,
        closeTo(tester.getCenter(find.text(word)).dy, 1),
        reason: 'on the line of $word',
      );
    }
    expect(tester.getTopLeft(find.text('bbbbbbbb')).dx, left);
    expect(tester.getTopLeft(find.text('cccccccc')).dx, left);
  });
}
