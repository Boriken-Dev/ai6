import 'dart:ui' show Brightness, Color, Size;

import 'package:caney/appearance.dart'
    show AppearanceChoice, AppearanceSettings, BasicLooks, LookTokens;
import 'package:caney/shell.dart' show SegmentedChoice;
import 'package:caney/testing.dart' show checkLook;
import 'package:flutter_svg/flutter_svg.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:flutter/services.dart' show LogicalKeyboardKey;
import 'package:material_ui/material_ui.dart'
    show
        BuildContext,
        Builder,
        Focus,
        Icon,
        IconTheme,
        IconThemeData,
        Icons,
        MaterialApp,
        Row,
        Scaffold,
        Semantics,
        SizedBox,
        Switch,
        TargetPlatform,
        Theme,
        ThemeData,
        ThemeMode;
import 'package:outer_office/main.dart';
import 'package:outer_office/routes/oo_route.dart';
import 'package:outer_office/access/operator_preferences.dart';
import 'package:outer_office/theme/oo_icon.dart';
import 'package:outer_office/widgets/oo_data_table.dart' show OoDensity;
import 'package:outer_office/theme/oo_theme.dart';
import 'package:shared_preferences/shared_preferences.dart';

import 'contrast.dart';
import 'looks.dart';
import 'shell_test.dart' show demoAt;

void main() {
  test('the ratio check fails the kit colours it was written to catch', () {
    // Classic's warning and Night Ops' danger as the design kit shipped them.
    expect(
      contrast(const Color(0xFFA66B21), const Color(0xFFF5E8D2)),
      lessThan(4.5),
    );
    expect(
      contrast(const Color(0xFFD65154), const Color(0xFF0D1C28)),
      lessThan(4.5),
    );
    expect(contrast(const Color(0xFF000000), const Color(0xFFFFFFFF)), 21);
    // Classic's muted and Red File's accent before this check covered `bg` and `raised`.
    expect(
      contrast(const Color(0xFF71685A), const Color(0xFFE6D6BB)),
      lessThan(4.5),
    );
    expect(
      contrast(const Color(0xFFE5555C), const Color(0xFF351725)),
      lessThan(4.5),
    );
  });

  for (final theme in OoSide.values) {
    test('${theme.label} meets the ratio of every pair it draws', () {
      for (final tokens in [
        theme.tokens,
        ooTheme(theme, highContrast: true).extension<OoTokens>()!,
      ]) {
        expect(tokens.series, hasLength(8));
        for (final (name, foreground, background, minimum) in actualUsePairs(
          tokens,
        )) {
          expect(
            contrast(foreground, background),
            greaterThanOrEqualTo(minimum),
            reason:
                '${theme.label}${tokens.decorated ? '' : ' (high contrast)'}: '
                '$name',
          );
        }
      }
    });

    test('${theme.label} chart series stay apart', () {
      expect(
        seriesProblems(theme.tokens.series, theme.tokens.surface),
        isEmpty,
        reason: theme.label,
      );
    });
  }

  group("caney's look", () {
    for (final look in ooLooks()) {
      test('${look.id} passes caney\'s check on both sides', () {
        // Outer Office has no PictureFrame, so no words on a bar over a picture.
        final problems = checkLook(look)
            .where((problem) => !problem.contains(' on a bar over '));
        expect(problems, isEmpty);
      });
    }

    test('the looks are offered in this order, Office first', () {
      expect(
        [for (final look in ooLooks()) (look.id, look.label)],
        [
          ('office', 'Office'),
          ('dossier', 'Dossier'),
          ('black-ops', 'Black Ops'),
          ('red-file', 'Red File'),
          ('contrast', 'High contrast'),
        ],
      );
    });

    for (final theme in OoSide.values) {
      test('${theme.label} puts its look in the Material theme', () {
        final data = ooTheme(theme);
        // The colours are the look's; its density is the person's choice (`density_rule_test`).
        final look = theme.tokens.look.copyWith(
          density: OoDensity.comfortable.visual,
        );
        expect(data.extension<LookTokens>(), look);
        expect(data.extension<OoTokens>()!.look, look);
      });
    }
  });

  test('High contrast is caney\'s, with chart colours that read on it', () {
    for (final (brightness, side) in [
      (Brightness.light, BasicLooks.contrast.light),
      (Brightness.dark, BasicLooks.contrast.dark),
    ]) {
      final tokens = ooLook('contrast')
          .theme(brightness)
          .extension<OoTokens>()!;
      expect(tokens.bg, side.tokens.bg);
      expect(tokens.accent, side.tokens.accent);
      expect(tokens.decorated, isFalse);
      expect(tokens.hero, isNull);
      expect(seriesProblems(tokens.series, tokens.surface), isEmpty);
    }
  });

  test('the series check fails the palette it was written to catch', () {
    // Night Ops' first two series before: its gold accent and an orange.
    final before = [
      const Color(0xFFD6A958),
      const Color(0xFFE69F00),
      ...OoSide.officeDark.tokens.series.skip(2),
    ];
    expect(
      seriesProblems(before, OoSide.officeDark.tokens.surface),
      contains(startsWith('slots 0 and 1 look alike')),
    );
  });

  test('high contrast draws no ornament in any theme', () {
    const white = Color(0xFFFFFFFF);
    for (final theme in OoSide.values) {
      final plain = theme.tokens.plain;
      expect(theme.tokens.decorated, isTrue, reason: theme.label);
      expect(plain.decorated, isFalse, reason: theme.label);
      expect(plain.glow(white), isEmpty, reason: theme.label);
      expect(theme.tokens.glow(white), isNotEmpty, reason: theme.label);
      expect(plain.accentGradient, [plain.accent, plain.accent]);
      expect(plain.gradient(plain.raised, plain.surface), [
        plain.raised,
        plain.raised,
      ]);
      expect(plain.hero, isNull, reason: theme.label);
      expect(plain.backdrop, isNull, reason: theme.label);
      // Carried by copyWith; lerp keeps it off from either side.
      expect(
        plain.copyWith(look: plain.look.copyWith(accent: white)).decorated,
        isFalse,
      );
      for (final t in [0.0, 0.5, 1.0]) {
        expect(theme.tokens.lerp(plain, t).decorated, isFalse);
        expect(plain.lerp(theme.tokens, t).decorated, isFalse);
      }
      expect(theme.tokens.lerp(theme.tokens, 0.5).decorated, isTrue);
    }
  });

  test('only Red File has no wallpaper', () {
    for (final theme in OoSide.values) {
      expect(
        theme.tokens.backdrop == null,
        theme.look == 'red-file',
        reason: theme.label,
      );
    }
  });

  test('a chip\'s words are in the text\'s own family, in every theme', () {
    for (final theme in OoSide.values) {
      final data = ooTheme(theme);
      expect(
        data.chipTheme.labelStyle?.fontFamily,
        data.textTheme.labelLarge?.fontFamily,
        reason: theme.label,
      );
      expect(data.chipTheme.labelStyle?.fontFamily, isNotNull);
    }
  });

  test('the Material theme takes every colour from the tokens', () {
    for (final theme in OoSide.values) {
      final tokens = theme.tokens;
      final data = ooTheme(theme);
      final scheme = data.colorScheme;
      expect(scheme.brightness, theme.brightness);
      expect(scheme.primary, tokens.accent);
      expect(scheme.onPrimary, tokens.bg);
      expect(scheme.surface, tokens.surface);
      expect(scheme.onSurface, tokens.text);
      expect(scheme.onSurfaceVariant, tokens.muted);
      expect(scheme.surfaceContainer, tokens.raised);
      expect(scheme.outline, tokens.muted);
      expect(scheme.outlineVariant, tokens.border);
      expect(scheme.error, tokens.danger);
      expect(data.scaffoldBackgroundColor, tokens.bg);
      expect(data.extension<OoTokens>()!.accent, tokens.accent);
    }
  });

  test('state colours come from the tokens', () {
    final tokens = OoSide.officeLight.tokens;
    expect(tokens.stateColor('working'), tokens.success);
    expect(tokens.stateColor('blocked'), tokens.warning);
    expect(tokens.stateColor('verifying'), tokens.warning);
    expect(tokens.stateColor('held'), tokens.warning);
    for (final state in ['stalled', 'failed', 'quarantined']) {
      expect(tokens.stateColor(state), tokens.danger, reason: state);
    }
    expect(tokens.stateColor('parked'), tokens.accent);
    for (final state in ['queued', 'done', 'abandoned']) {
      expect(tokens.stateColor(state), tokens.muted, reason: state);
    }
    expect(boardStates, hasLength(11));
  });

  test('high contrast and turning the wallpaper off drop the wallpaper and '
      'the hero art', () {
    final contrasted = ooTheme(
      OoSide.dossierDark,
      highContrast: true,
    ).extension<OoTokens>()!;
    expect(contrasted.border, BasicLooks.contrast.dark.tokens.border);
    expect(contrasted.backdrop, isNull);
    expect(contrasted.hero, isNull);
    for (final theme in OoSide.values) {
      final off = ooTheme(theme, backdrop: false).extension<OoTokens>()!;
      expect(off.backdrop, isNull, reason: theme.label);
      expect(off.hero, isNull, reason: theme.label);
      expect(off.decorated, isTrue, reason: theme.label);
      expect(ooTheme(theme).extension<OoTokens>()!.hero, isNotNull);
    }
    expect(
      ooTheme(OoSide.dossierDark).extension<OoTokens>()!.backdrop,
      isNotNull,
    );
  });

  group('the app follows', () {
    Future<OoTokens> tokensIn(
      WidgetTester tester,
      AppearanceChoice choice,
    ) async {
      final appearance = OoAppearance(choice: choice);
      addTearDown(appearance.dispose);
      late OoTokens tokens;
      await tester.pumpWidget(
        OoMaterialApp(
          appearance: appearance,
          title: 'test',
          home: Builder(
            builder: (BuildContext context) {
              tokens = OoTokens.of(context);
              return const SizedBox();
            },
          ),
        ),
      );
      await tester.pumpAndSettle();
      return tokens;
    }

    testWidgets('the system between a look\'s two sides', (tester) async {
      addTearDown(tester.platformDispatcher.clearPlatformBrightnessTestValue);
      tester.platformDispatcher.platformBrightnessTestValue = Brightness.light;
      expect(
        (await tokensIn(tester, const AppearanceChoice())).bg,
        OoSide.officeLight.tokens.bg,
      );
      tester.platformDispatcher.platformBrightnessTestValue = Brightness.dark;
      expect(
        (await tokensIn(tester, const AppearanceChoice())).bg,
        OoSide.officeDark.tokens.bg,
      );
      expect(
        (await tokensIn(tester, OoSide.dossierLight.choice)).bg,
        OoSide.dossierLight.tokens.bg,
      );
    });

    testWidgets('the system high-contrast setting', (tester) async {
      addTearDown(
        tester.platformDispatcher.clearAccessibilityFeaturesTestValue,
      );
      tester.platformDispatcher.accessibilityFeaturesTestValue =
          const FakeAccessibilityFeatures(highContrast: true);
      final tokens = await tokensIn(tester, OoSide.officeLight.choice);
      expect(tokens.bg, BasicLooks.contrast.light.tokens.bg);
      expect(tokens.backdrop, isNull);
    });

    testWidgets('the system reduced-motion setting', (tester) async {
      addTearDown(
        tester.platformDispatcher.clearAccessibilityFeaturesTestValue,
      );
      tester.platformDispatcher.accessibilityFeaturesTestValue =
          const FakeAccessibilityFeatures(disableAnimations: true);
      late ThemeData theme;
      final appearance = OoAppearance(choice: OoSide.dossierDark.choice);
      addTearDown(appearance.dispose);
      await tester.pumpWidget(
        OoMaterialApp(
          appearance: appearance,
          title: 'test',
          home: Builder(
            builder: (context) {
              theme = Theme.of(context);
              return const SizedBox();
            },
          ),
        ),
      );
      Duration transition() => theme
          .pageTransitionsTheme
          .builders[TargetPlatform.android]!
          .transitionDuration;
      expect(transition(), Duration.zero);
      // Changing the look does not animate either.
      appearance.choose(look: 'red-file');
      await tester.pump();
      expect(theme.scaffoldBackgroundColor, OoSide.redFileDark.tokens.bg);
      tester.platformDispatcher.clearAccessibilityFeaturesTestValue();
      await tester.pumpAndSettle();
      expect(transition(), greaterThan(Duration.zero));
    });
  });

  testWidgets('a chosen look and mode survive a restart, System by its name', (
    tester,
  ) async {
    SharedPreferences.setMockInitialValues({});
    MissionBoard started() {
      final board = MissionBoard(
        apiOrigin: Uri.parse('https://oo.example'),
        pollInterval: null,
        appearance: AppearancePreferences(SharedPreferences.getInstance()),
      );
      addTearDown(board.dispose);
      return board;
    }

    final first = started();
    await first.appearance!.restore(first);
    expect(first.look, const AppearanceChoice());
    expect(first.backdrop, isTrue);
    first.looks.choose(look: 'red-file');
    await tester.pump();
    final stored = await SharedPreferences.getInstance();
    expect(stored.getKeys(), {
      AppearancePreferences.lookKey,
    }, reason: 'a mode nobody chose is not kept as one');
    first.looks.choose(mode: ThemeMode.system);
    first.setBackdrop(false);
    await tester.pump();
    expect(stored.getString(AppearancePreferences.lookKey), 'red-file');
    expect(stored.getString(AppearancePreferences.modeKey), 'system');
    expect(stored.getKeys(), hasLength(2));

    final restarted = started();
    await restarted.appearance!.restore(restarted);
    expect(
      restarted.look,
      const AppearanceChoice(look: 'red-file', mode: 'system'),
    );
    expect(restarted.backdrop, isTrue);
  });

  testWidgets('a theme kept on the device is moved once to the two keys', (
    tester,
  ) async {
    for (final key in ['oo.pre_sign_in_theme', 'oo.theme']) {
      for (final (theme, look, mode) in [
        ('night-ops', 'office', 'dark'),
        ('light', 'office', 'light'),
        ('classic', 'dossier', 'light'),
        ('dusk', 'dossier', 'dark'),
        ('black-ops', 'black-ops', 'dark'),
        ('red-file', 'red-file', 'dark'),
        ('system', 'office', 'system'),
        ('dusk-x', '', ''),
      ]) {
        SharedPreferences.setMockInitialValues({key: theme});
        final board = MissionBoard(
          apiOrigin: Uri.parse('https://oo.example'),
          pollInterval: null,
        );
        addTearDown(board.dispose);
        await AppearancePreferences(SharedPreferences.getInstance())
            .restore(board);
        expect(board.look, AppearanceChoice(look: look, mode: mode));
        final stored = await SharedPreferences.getInstance();
        if (look.isEmpty) continue;
        expect(stored.getString(AppearancePreferences.lookKey), look);
        expect(stored.getString(AppearancePreferences.modeKey), mode);
        expect(stored.containsKey('oo.pre_sign_in_theme'), isFalse);
      }
    }
  });

  testWidgets('every kit icon parses and renders at the icon theme size', (
    tester,
  ) async {
    final semantics = tester.ensureSemantics();
    for (final name in OoIconName.values) {
      final picture = await tester.runAsync(
        () => vg.loadPicture(SvgAssetLoader(name.asset), null),
      );
      expect(picture!.size, const Size(24, 24), reason: name.file);
      picture.picture.dispose();
    }
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: IconTheme(
            data: const IconThemeData(size: 20, color: Color(0xFF2A6D84)),
            child: Row(
              children: [
                for (final name in OoIconName.values)
                  OoIcon(name, semanticLabel: name.file),
                const Icon(Icons.check),
              ],
            ),
          ),
        ),
      ),
    );
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 100)),
    );
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    expect(OoIconName.values, hasLength(25));
    for (final name in OoIconName.values) {
      final duotone = await tester.runAsync(
        () => vg.loadPicture(SvgAssetLoader(name.duotoneAsset), null),
      );
      expect(duotone!.size, const Size(24, 24), reason: name.duotoneAsset);
      duotone.picture.dispose();
    }
    for (final name in OoIconName.values) {
      expect(
        tester.getSize(find.bySemanticsLabel(name.file)),
        const Size(20, 20),
        reason: name.file,
      );
    }
    semantics.dispose();
  });

  group('the appearance settings', () {
    /// The tile of a look, by the name on it.
    Finder tile(String label) => find
        .ancestor(
          of: find.text(label),
          matching: find.byWidgetPredicate(
            (widget) => widget is Semantics && widget.properties.button == true,
          ),
        )
        .first;

    bool isSelected(WidgetTester tester, String label) =>
        tester.widget<Semantics>(tile(label)).properties.selected ?? false;

    for (final size in const [Size(1440, 900), Size(390, 844)]) {
      for (final scale in [1.0, 2.0]) {
        testWidgets('open from the account button at ${size.width.toInt()} px, '
            'text x$scale, and apply a choice at once', (tester) async {
          tester.platformDispatcher.textScaleFactorTestValue = scale;
          addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
          final board = await demoAt(tester, size);
          final semantics = tester.ensureSemantics();
          await tester.tap(find.byTooltip('Your account and settings'));
          await tester.pumpAndSettle();
          expect(tester.takeException(), isNull);
          expect(find.byType(AppearanceSettings), findsOneWidget);
          expect(find.text('Wallpaper'), findsOneWidget);
          expect(find.text(OperatorAppearance.wallpaperHint), findsOneWidget);
          expect(find.text('Language'), findsNothing);
          // The panel is narrow, so the looks are a menu.
          await tester.tap(find.text('Office'));
          await tester.pumpAndSettle();
          await tester.ensureVisible(find.text('Dossier'));
          await tester.tap(find.text('Dossier'));
          await tester.pumpAndSettle();
          expect(board.look, const AppearanceChoice(look: 'dossier'));
          final modes = tester.widget<SegmentedChoice<ThemeMode>>(
            find.byType(SegmentedChoice<ThemeMode>),
          );
          expect(modes.selected, ThemeMode.system);
          modes.onChanged!(ThemeMode.dark);
          await tester.pumpAndSettle();
          expect(
            board.look,
            const AppearanceChoice(look: 'dossier', mode: 'dark'),
          );
          expect(
            OoTokens.of(tester.element(find.text('Wallpaper'))).bg,
            OoSide.dossierDark.tokens.bg,
          );
          expect(tester.takeException(), isNull);
          semantics.dispose();
        });
      }
    }

    testWidgets('show each look as a tile on the page, by pointer and by '
        'keyboard', (tester) async {
      final board = await demoAt(tester, const Size(1440, 900));
      await tester.binding.handlePushRoute('/profile?tab=preferences');
      await tester.pumpAndSettle();
      final semantics = tester.ensureSemantics();
      for (final look in ooLooks()) {
        expect(find.text(look.label), findsOneWidget);
      }
      expect(isSelected(tester, 'Office'), isTrue);
      await tester.tap(find.text('Dossier'));
      await tester.pumpAndSettle();
      expect(board.look.look, 'dossier');
      expect(isSelected(tester, 'Dossier'), isTrue);
      expect(isSelected(tester, 'Office'), isFalse);
      // The name and a check mark say which is chosen, not colour alone.
      expect(
        find.descendant(
          of: tile('Dossier'),
          matching: find.byIcon(Icons.check),
        ),
        findsOneWidget,
      );
      Focus.of(tester.element(find.text('Black Ops'))).requestFocus();
      await tester.pump();
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pumpAndSettle();
      expect(board.look.look, 'black-ops');
      await tester.sendKeyEvent(LogicalKeyboardKey.tab);
      await tester.sendKeyEvent(LogicalKeyboardKey.space);
      await tester.pumpAndSettle();
      expect(board.look.look, 'red-file');
      semantics.dispose();
    });

    testWidgets('under high contrast the wallpaper shows off and the choice '
        'is kept', (tester) async {
      addTearDown(
        tester.platformDispatcher.clearAccessibilityFeaturesTestValue,
      );
      tester.platformDispatcher.accessibilityFeaturesTestValue =
          const FakeAccessibilityFeatures(highContrast: true);
      final board = await demoAt(tester, const Size(1440, 900));
      await tester.tap(find.byTooltip('Your account and settings'));
      await tester.pumpAndSettle();
      expect(find.text(OperatorAppearance.wallpaperOffHint), findsOneWidget);
      final wallpaper = tester.widget<Switch>(find.byType(Switch));
      expect(wallpaper.value, isFalse);
      expect(wallpaper.onChanged, isNull);
      expect(board.backdrop, isTrue);
    });

    testWidgets('an open native window follows the choice', (tester) async {
      final board = MissionBoard(
        apiOrigin: Uri.parse('https://oo.example'),
        pollInterval: null,
      );
      addTearDown(board.dispose);
      late OoTokens tokens;
      await tester.pumpWidget(
        boardThemedApp(
          board,
          title: 'Run s',
          home: Builder(
            builder: (context) {
              tokens = OoTokens.of(context);
              return const SizedBox();
            },
          ),
        ),
      );
      expect(tokens.bg, OoSide.officeLight.tokens.bg);
      board.looks.choose(look: 'dossier', mode: ThemeMode.dark);
      board.setBackdrop(false);
      await tester.pumpAndSettle();
      expect(tokens.bg, OoSide.dossierDark.tokens.bg);
      expect(tokens.backdrop, isNull);
      expect(tokens.hero, isNull);
    });
  });
}
