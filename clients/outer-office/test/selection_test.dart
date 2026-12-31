import 'package:flutter/gestures.dart' show kLongPressTimeout;
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/theme/oo_theme.dart';

import 'looks.dart';

void main() {
  const behind = 'words of the page behind';
  const inside = 'words of the dialog';

  Future<List<Object?>> open(
    WidgetTester tester,
    void Function(BuildContext context) over,
  ) async {
    final copied = <Object?>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'Clipboard.setData') {
          copied.add((call.arguments as Map)['text']);
        }
        return null;
      },
    );
    await tester.pumpWidget(
      OoMaterialApp(
        appearance: ooAppearance(OoSide.officeLight, wallpaper: false),
        title: 'test',
        home: Scaffold(
          body: Builder(
            builder: (context) => Column(
              children: [
                const Expanded(child: Center(child: Text(behind))),
                TextButton(
                  onPressed: () => over(context),
                  child: const Text('open'),
                ),
              ],
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    return copied;
  }

  /// Selects all there is to select in the window and copies it.
  Future<void> copyAll(WidgetTester tester) async {
    for (final key in [LogicalKeyboardKey.keyA, LogicalKeyboardKey.keyC]) {
      await tester.sendKeyDownEvent(LogicalKeyboardKey.control);
      await tester.sendKeyEvent(key);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.control);
      await tester.pumpAndSettle();
    }
  }

  Future<void> longPress(WidgetTester tester, Offset at) async {
    final press = await tester.startGesture(at);
    await tester.pump(kLongPressTimeout + const Duration(milliseconds: 100));
    await press.up();
    await tester.pumpAndSettle();
  }

  TextSelection selected(WidgetTester tester, String text) => TextSelection(
    baseOffset: 0,
    extentOffset: tester
        .renderObject<RenderParagraph>(
          find.descendant(
            of: find.text(text, skipOffstage: false),
            matching: find.byType(RichText, skipOffstage: false),
            skipOffstage: false,
          ),
        )
        .selections
        .fold(0, (all, each) => all + each.end - each.start),
  );

  for (final (name, over) in <(String, void Function(BuildContext))>[
    (
      'dialog',
      (context) => showDialog<void>(
        context: context,
        builder: (_) => const AlertDialog(
          content: SizedBox(
            height: 500,
            child: Column(children: [Text(inside), TextField()]),
          ),
        ),
      ),
    ),
    (
      'sheet',
      (context) => showModalBottomSheet<void>(
        context: context,
        isScrollControlled: true,
        builder: (_) => const SizedBox(
          height: 500,
          child: Column(children: [Text(inside), TextField()]),
        ),
      ),
    ),
  ]) {
    testWidgets('a long press on a $name selects nothing of the page behind', (
      tester,
    ) async {
      await open(tester, over);
      final at = tester.getCenter(find.text(behind));
      await tester.tap(find.text('open'));
      await tester.pumpAndSettle();
      await longPress(tester, at);
      expect(selected(tester, behind).extentOffset, 0);
      await longPress(tester, tester.getCenter(find.text(inside)));
      expect(selected(tester, inside).extentOffset, isPositive);
    });

    testWidgets('select all with a $name open copies none of the page', (
      tester,
    ) async {
      final copied = await open(tester, over);
      await tester.tap(find.text('open'));
      await tester.pumpAndSettle();
      await longPress(tester, tester.getCenter(find.text(inside)));
      await copyAll(tester);
      expect(copied.join(), contains(inside));
      expect(copied.join(), isNot(contains(behind)));
    });
  }

  testWidgets('a page under an open menu of an anchor is not selected', (
    tester,
  ) async {
    final menu = MenuController();
    final copied = <Object?>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'Clipboard.setData') {
          copied.add((call.arguments as Map)['text']);
        }
        return null;
      },
    );
    await tester.pumpWidget(
      OoMaterialApp(
        appearance: ooAppearance(OoSide.officeLight, wallpaper: false),
        title: 'test',
        home: Scaffold(
          body: Column(
            children: [
              MenuAnchor(
                controller: menu,
                menuChildren: const [
                  OoOverPage(),
                  SizedBox(height: 200, width: 300, child: Text(inside)),
                ],
              ),
              const Text(behind),
            ],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    final under = tester.getCenter(find.text(behind));
    menu.open();
    await tester.pumpAndSettle();
    // On the menu, where the page's words are under it.
    await longPress(tester, under);
    await copyAll(tester);
    expect(copied.join(), isNot(contains(behind)));
    menu.close();
    await tester.pumpAndSettle();
    await longPress(tester, tester.getCenter(find.text(behind)));
    expect(selected(tester, behind).extentOffset, isPositive);
  });

  testWidgets('a page is selectable again once what was over it is gone', (
    tester,
  ) async {
    await open(
      tester,
      (context) => showDialog<void>(
        context: context,
        builder: (_) => const AlertDialog(content: Text(inside)),
      ),
    );
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
    await tester.tapAt(const Offset(5, 5));
    await tester.pumpAndSettle();
    await longPress(tester, tester.getCenter(find.text(behind)));
    expect(selected(tester, behind).extentOffset, isPositive);
  });
}
