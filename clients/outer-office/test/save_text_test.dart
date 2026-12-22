@TestOn('vm')
library;

import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/assistant/export.dart' as exporting;

void main() {
  late Directory folder;
  late BuildContext context;

  Future<void> show(WidgetTester tester) async {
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
    folder = (await tester.runAsync(Directory.systemTemp.createTemp))!;
    addTearDown(() => folder.deleteSync(recursive: true));
    final before = exporting.saveFolder;
    exporting.saveFolder = () => folder.path;
    addTearDown(() => exporting.saveFolder = before);
  }

  testWidgets('a document is saved in the Downloads folder with no dialog, and '
      'the path is told', (tester) async {
    await show(tester);
    final where = await tester.runAsync(
      () => exporting.saveText(context, 'moneypenny-c-1.md', 'héllo'),
    );
    expect(where, '${folder.path}${Platform.pathSeparator}moneypenny-c-1.md');
    expect(File(where!).readAsStringSync(), 'héllo');
  });

  testWidgets('a file that is there is never written over', (tester) async {
    await show(tester);
    final first = await tester.runAsync(
      () => exporting.saveText(context, 'report.md', 'one'),
    );
    final second = await tester.runAsync(
      () => exporting.saveText(context, 'report.md', 'two'),
    );
    expect(second, isNot(first));
    expect(second, endsWith('report (2).md'));
    expect(File(first!).readAsStringSync(), 'one');
    expect(File(second!).readAsStringSync(), 'two');
  });

  testWidgets('a name with a place in it is refused', (tester) async {
    await show(tester);
    final outcome = await tester.runAsync(() async {
      try {
        await exporting.saveText(context, '../x.md', 'no');
        return 'saved';
      } on ArgumentError {
        return 'refused';
      }
    });
    expect(outcome, 'refused');
    expect(folder.listSync(), isEmpty);
  });

  testWidgets('the media type follows the name', (tester) async {
    expect(exporting.saveMediaType('a.md'), startsWith('text/markdown'));
    expect(
      exporting.saveMediaType('a.jsonl'),
      startsWith('application/x-ndjson'),
    );
    expect(exporting.saveMediaType('a.txt'), startsWith('text/plain'));
  });
}
