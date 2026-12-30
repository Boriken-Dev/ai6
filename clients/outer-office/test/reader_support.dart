import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher_platform_interface/url_launcher_platform_interface.dart';

import 'link_open_test.dart' show FakeLauncher;

export 'link_open_test.dart' show FakeLauncher;

/// Every text drawn, a kind of [RichText] of the reader's own included.
Iterable<RichText> richTexts(WidgetTester tester) =>
    tester.widgetList<RichText>(find.byWidgetPredicate((w) => w is RichText));

/// What every text says, joined by `|`.
String plainText(WidgetTester tester) =>
    richTexts(tester).map((rich) => rich.text.toPlainText()).join('|');

/// Every span that holds text, of every text drawn.
List<TextSpan> textSpans(WidgetTester tester) {
  final spans = <TextSpan>[];
  for (final rich in richTexts(tester)) {
    rich.text.visitChildren((span) {
      if (span is TextSpan && (span.text ?? '').isNotEmpty) spans.add(span);
      return true;
    });
  }
  return spans;
}

/// The words that are links, in the order drawn.
List<String> linkWords(WidgetTester tester) => [
  for (final span in textSpans(tester))
    if (span.recognizer != null) span.text!,
];

/// Where the first text holding [words] draws them.
Offset placeOf(WidgetTester tester, String words) {
  final finder = find.byWidgetPredicate(
    (widget) => widget is RichText && widget.text.toPlainText().contains(words),
  );
  expect(finder, findsWidgets, reason: 'no text holds "$words"');
  final paragraph = tester.renderObject<RenderParagraph>(finder.first);
  final offset = paragraph.text.toPlainText().indexOf(words) + 1;
  final boxes = paragraph.getBoxesForSelection(
    TextSelection(baseOffset: offset, extentOffset: offset + 1),
  );
  return paragraph.localToGlobal(boxes.first.toRect().center);
}

/// Presses the first [words] drawn.
Future<void> tapWords(WidgetTester tester, String words) async {
  await tester.tapAt(placeOf(tester, words));
  await tester.pumpAndSettle();
}

/// A stand-in for the system that opens addresses, in place until the test ends.
FakeLauncher fakeSystem() {
  final before = UrlLauncherPlatform.instance;
  final system = FakeLauncher();
  UrlLauncherPlatform.instance = system;
  addTearDown(() => UrlLauncherPlatform.instance = before);
  return system;
}

/// The address a dialog shows before it is opened, as it is written.
String shownAddress(WidgetTester tester) => tester
    .widget<Text>(find.byKey(const Key('address')))
    .textSpan!
    .toPlainText(includeSemanticsLabels: false);

/// Presses [button] of a dialog that takes no press in its first half second.
Future<void> pressHeld(WidgetTester tester, String button) async {
  await tester.pump(const Duration(milliseconds: 600));
  await tester.tap(find.text(button));
  await tester.pumpAndSettle();
}
