import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/shell/oo_notices.dart';
import 'package:outer_office/theme/oo_theme.dart';
import 'package:outer_office/widgets/oo_command_line.dart';

/// A whole command a person is to run is a line that can be selected and copied.
void main() {
  testWidgets('the command is one selectable line and its button copies it', (
    tester,
  ) async {
    String? copied;
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'Clipboard.setData') {
          copied = (call.arguments as Map)['text'] as String;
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
    const command = 'ai6 pools add-login claude-team beta --handler claude';
    await tester.pumpWidget(
      MaterialApp(
        theme: ooTheme(OoThemeId.classic),
        home: const Scaffold(
          body: OoNoticeHost(main: true, child: OoCommandLine(command)),
        ),
      ),
    );
    expect(find.byKey(const ValueKey('command-line')), findsOneWidget);
    expect(find.textContaining('`'), findsNothing);
    await tester.tap(find.byKey(const ValueKey('command-line-copy')));
    await tester.pump();
    expect(copied, command);
    expect(find.text('Copied the command'), findsOneWidget);
  });

  testWidgets(
    'a narrow page breaks the line between words, never inside a flag, '
    'and what is selected is the command as written',
    (tester) async {
      String? copied;
      tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        (call) async {
          if (call.method == 'Clipboard.setData') {
            copied = (call.arguments as Map)['text'] as String;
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
      const command = 'ai6 pools add-login claude-team beta --handler claude';
      await tester.pumpWidget(
        MaterialApp(
          theme: ooTheme(OoThemeId.classic),
          home: const Scaffold(
            body: Center(
              child: SizedBox(
                width: 180,
                child: OoNoticeHost(main: true, child: OoCommandLine(command)),
              ),
            ),
          ),
        ),
      );
      final flag = find.text('--handler ');
      expect(flag, findsOneWidget, reason: 'a flag is drawn as one piece');
      final one = tester.getSize(find.text('ai6 ')).height;
      expect(tester.getSize(flag).height, one, reason: 'on one line');
      expect(
        tester.getTopLeft(find.text('claude')).dy,
        greaterThan(tester.getTopLeft(find.text('ai6 ')).dy),
        reason: 'the command wrapped at this width',
      );
      tester
          .state<SelectableRegionState>(find.byType(SelectableRegion))
          .selectAll();
      await tester.pump();
      final region = tester.state<SelectableRegionState>(
        find.byType(SelectableRegion),
      );
      // What a person's Ctrl+C does; the deprecation is of the toolbar's own way in.
      // ignore: deprecated_member_use
      region.copySelection(SelectionChangedCause.toolbar);
      await tester.pump();
      expect(copied, command);
    },
  );
}
