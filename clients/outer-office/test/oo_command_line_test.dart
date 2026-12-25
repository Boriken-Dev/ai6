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
    expect(
      tester
          .widget<SelectableText>(find.byKey(const ValueKey('command-line')))
          .data,
      command,
    );
    expect(find.textContaining('`'), findsNothing);
    await tester.tap(find.byKey(const ValueKey('command-line-copy')));
    await tester.pump();
    expect(copied, command);
    expect(find.text('Copied the command'), findsOneWidget);
  });
}
