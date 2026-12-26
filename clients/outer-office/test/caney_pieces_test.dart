import 'package:caney/shell.dart' show EmptyState, SettingsSwitch;
import 'package:flutter/semantics.dart' show SemanticsFlag;
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/oo_empty.dart';
import 'package:outer_office/theme/oo_appearance.dart';
import 'package:outer_office/theme/oo_icon.dart';
import 'package:outer_office/theme/oo_theme.dart';

/// What the app now has caney draw: an empty page, a switch in the settings.
void main() {
  Widget app(Widget child, {double height = 600}) => OoMaterialApp(
    themeId: 'light',
    backdrop: false,
    title: 't',
    home: Scaffold(
      body: SizedBox(height: height, child: child),
    ),
  );

  group('an empty page is caney\'s EmptyState with our words in it', () {
    testWidgets('title, prose with code in it, a control and the buttons', (
      tester,
    ) async {
      var pressed = 0;
      await tester.pumpWidget(
        app(
          OoEmptyState(
            icon: OoIconName.settings,
            title: 'No Missions yet.',
            body: 'Run `ai6 mission new` or ask Moneypenny.',
            controls: const Text('a picker'),
            action: ('New Mission', () => pressed++),
            secondary: [('Learn more', () {})],
          ),
        ),
      );
      expect(find.byType(EmptyState), findsOneWidget);
      expect(find.text('No Missions yet.'), findsOneWidget);
      // The backticks are read as code and are not shown.
      expect(find.textContaining('ai6 mission new'), findsOneWidget);
      expect(find.textContaining('`'), findsNothing);
      expect(find.text('a picker'), findsOneWidget);
      expect(find.text('Learn more'), findsOneWidget);
      await tester.tap(find.text('New Mission'));
      expect(pressed, 1);
      expect(find.byType(OoIcon), findsOneWidget);
    });

    testWidgets('where the room is low the picture goes and the words stay', (
      tester,
    ) async {
      await tester.pumpWidget(
        app(
          const OoEmptyState(
            icon: OoIconName.settings,
            title: 'Nothing here.',
            body: 'Words.',
          ),
          height: 150,
        ),
      );
      expect(find.byType(OoIcon), findsNothing);
      expect(find.text('Nothing here.'), findsOneWidget);
    });

    testWidgets('a source that could not be read is a problem, one the person '
        'may not read is not', (tester) async {
      final board = MissionBoard(
        apiOrigin: Uri.parse('https://oo.example'),
        pollInterval: null,
        client: MockClient((request) async => http.Response('[]', 404)),
      );
      addTearDown(board.dispose);
      const unavailable = OoEmptyState(
        icon: OoIconName.settings,
        title: 'x could not be read.',
        body: 'b',
        problem: true,
      );
      await tester.pumpWidget(app(unavailable));
      expect(
        tester.widget<EmptyState>(find.byType(EmptyState)).problem,
        isTrue,
      );
      await tester.pumpWidget(
        app(
          const OoEmptyState(icon: OoIconName.settings, title: 'x', body: 'b'),
        ),
      );
      expect(
        tester.widget<EmptyState>(find.byType(EmptyState)).problem,
        isFalse,
      );
    });
  });

  group('settings', () {
    Widget chooser({required bool backdrop, ValueChanged<bool>? onBackdrop}) =>
        app(
          SingleChildScrollView(
            child: OoAppearanceChooser(
              themeId: 'light',
              backdrop: backdrop,
              onTheme: (_) {},
              onBackdrop: onBackdrop ?? (_) {},
            ),
          ),
          height: 1000,
        );

    testWidgets('the Wallpaper switch is caney\'s, with its words', (
      tester,
    ) async {
      final chosen = <bool>[];
      await tester.pumpWidget(chooser(backdrop: true, onBackdrop: chosen.add));
      expect(find.byType(SettingsSwitch), findsOneWidget);
      expect(find.text('Wallpaper'), findsOneWidget);
      expect(find.text(OoAppearanceChooser.wallpaperHint), findsOneWidget);
      // A press anywhere on the row changes it.
      await tester.tap(find.text(OoAppearanceChooser.wallpaperHint));
      expect(chosen, [false]);
      final semantics = tester.ensureSemantics();
      final node = tester.getSemantics(find.byType(Switch));
      expect(
        node.getSemanticsData().hasFlag(SemanticsFlag.hasToggledState),
        isTrue,
      );
      semantics.dispose();
    });
  });
}
