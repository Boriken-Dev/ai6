import 'package:flutter/gestures.dart' show PointerDeviceKind, kSecondaryButton;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'links_test.dart' show demoAt;

void main() {
  testWidgets('a link\'s menu closes on the next press, also one on the link '
      'it is of', (tester) async {
    await demoAt(tester, '/overview');
    final link = find.text('Operation harbor').first;
    // caney's menu entries are text buttons of its own.
    final open = find.widgetWithText(TextButton, 'Open');
    expect(open, findsNothing);
    await tester.tap(
      link,
      buttons: kSecondaryButton,
      kind: PointerDeviceKind.mouse,
    );
    await tester.pumpAndSettle();
    expect(open, findsOneWidget);

    // A menu opens down and to the right of the press, so the link's left end stays bare.
    // Held and not let go: a whole press would open the item as well.
    final press = await tester.startGesture(
      tester.getTopLeft(link) + const Offset(2, 2),
      kind: PointerDeviceKind.mouse,
    );
    await tester.pumpAndSettle();
    expect(open, findsNothing);
    await press.cancel();
  });
}
