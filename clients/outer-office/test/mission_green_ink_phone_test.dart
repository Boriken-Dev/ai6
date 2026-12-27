// A Mission's page that waits on green ink, on a screen too narrow or too short for the request
// above the tabs: the page scrolls as a whole and everything on it can be reached.
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/green_ink/green_ink_page.dart';

import 'links_test.dart' show demoAt;

const _mission = '/missions?operation_id=G&mission_id=mission-010';

void main() {
  for (final size in const [
    Size(420, 844),
    Size(360, 640),
    Size(844, 390),
    Size(1400, 900),
  ]) {
    testWidgets('at ${size.width.toInt()} by ${size.height.toInt()} nothing '
        'overflows, the request is whole and the tabs are reached', (
      tester,
    ) async {
      await demoAt(tester, _mission, size: size);
      expect(tester.takeException(), isNull);
      expect(find.text('Waiting on green ink: decide it here'), findsOneWidget);

      // The request has no scroll of its own inside the page's.
      final request = find.byType(GreenInkRequestView);
      expect(request, findsOneWidget);
      expect(
        tester
            .stateList<ScrollableState>(
              find.descendant(
                of: find.byType(GreenInkPage),
                matching: find.byType(Scrollable),
              ),
            )
            .where(
              (scrollable) =>
                  axisDirectionToAxis(scrollable.axisDirection) ==
                      Axis.vertical &&
                  scrollable.position.maxScrollExtent > 0,
            ),
        isEmpty,
      );

      final brief = find.text('Brief');
      for (
        var drags = 0;
        drags < 12 && brief.hitTestable().evaluate().isEmpty;
        drags++
      ) {
        await tester.drag(
          find.byKey(const ValueKey('mission-scroll')),
          Offset(0, -size.height / 2),
        );
        await tester.pumpAndSettle();
      }
      expect(brief.hitTestable(), findsOneWidget);
      expect(tester.takeException(), isNull);
    });
  }

  testWidgets('a tall page keeps the request in its box above the tabs', (
    tester,
  ) async {
    await demoAt(tester, _mission);
    expect(tester.takeException(), isNull);
    expect(find.byKey(const ValueKey('mission-scroll')), findsNothing);
    expect(find.text('Brief').hitTestable(), findsOneWidget);
  });
}
