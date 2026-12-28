import 'package:caney/shell.dart' show EmptyState, SettingsSwitch;

import 'dart:ui' show Tristate;

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:outer_office/access/operator_preferences.dart';
import 'package:outer_office/main.dart';
import 'package:outer_office/shell/oo_empty.dart';
import 'package:outer_office/theme/oo_icon.dart';
import 'package:outer_office/theme/oo_theme.dart';

import 'looks.dart';

/// What the app now has caney draw: an empty page, a switch in the settings.
void main() {
  Widget app(Widget child, {double height = 600}) => OoMaterialApp(
    appearance: ooAppearance(OoSide.officeLight, wallpaper: false),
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
    testWidgets('the Wallpaper switch is caney\'s, with its words', (
      tester,
    ) async {
      final board = MissionBoard(
        apiOrigin: Uri.parse('https://oo.example'),
        demo: true,
        pollInterval: null,
      );
      addTearDown(board.dispose);
      await tester.pumpWidget(
        app(
          ListenableBuilder(
            listenable: board,
            builder: (context, _) =>
                SingleChildScrollView(child: OperatorAppearance(board: board)),
          ),
          height: 1000,
        ),
      );
      expect(find.byType(SettingsSwitch), findsOneWidget);
      expect(find.text('Wallpaper'), findsOneWidget);
      expect(find.text(OperatorAppearance.wallpaperHint), findsOneWidget);
      // A press anywhere on the row changes it.
      await tester.tap(find.text(OperatorAppearance.wallpaperHint));
      await tester.pumpAndSettle();
      expect(board.backdrop, isFalse);
      final semantics = tester.ensureSemantics();
      final node = tester.getSemantics(find.byType(Switch));
      expect(
        node.getSemanticsData().flagsCollection.isToggled != Tristate.none,
        isTrue,
      );
      semantics.dispose();
    });
  });
}
