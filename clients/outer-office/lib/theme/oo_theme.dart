import 'package:caney/shell.dart' show ShellLook, ShellWordsScope;
import 'package:flutter/foundation.dart' show defaultTargetPlatform;
import 'package:material_ui/material_ui.dart';

import '../shell/oo_notices.dart';
import '../shell/oo_search.dart' show OoSearchWords;
import '../widgets/oo_data_table.dart' show OoDensity, OoTablePreferences;

import 'oo_tokens.dart';

export 'oo_tokens.dart';

/// The labelled rail's width, in logical pixels.
const double ooRailWidth = 226;

/// The icon rail's width, in logical pixels.
const double ooIconRailWidth = 72;

/// The display face of the wordmark and section labels: Cinzel (SIL OFL 1.1), bundled in
/// `assets/fonts/`. Body text stays Roboto.
const ooDisplayFamily = 'Cinzel';

/// A section label such as "RECENT ACTIVITY": Cinzel capitals in `accent`, which reads at
/// 4.5:1 on `surface` and `raised`.
TextStyle ooSectionLabel(BuildContext context) => TextStyle(
  fontFamily: ooDisplayFamily,
  fontWeight: FontWeight.w700,
  fontSize: 13,
  letterSpacing: 2.2,
  color: OoTokens.of(context).accent,
);

/// A filled button for a destructive step: `danger` with the readable one of `bg` and
/// `text` on it.
ButtonStyle ooDangerButton(OoTokens tokens) => FilledButton.styleFrom(
  backgroundColor: tokens.danger,
  foregroundColor: ooReadableOn(tokens.danger, tokens),
  shape: RoundedRectangleBorder(
    borderRadius: BorderRadius.circular(tokens.controlRadius),
  ),
).copyWith(backgroundBuilder: (context, states, child) => child!);

/// Whichever of `bg`, `surface` and `text` reads best on [color].
Color ooReadableOn(Color color, OoTokens tokens) => _readableOn(color, tokens);

/// The Material theme of one Outer Office theme.
///
/// [highContrast] applies [OoTokens.highContrast]; [reduceMotion] makes page transitions
/// instant; without [backdrop] no wallpaper is painted.
ThemeData ooTheme(
  OoThemeId id, {
  bool highContrast = false,
  bool reduceMotion = false,
  bool backdrop = true,
  OoDensity density = OoDensity.comfortable,
}) {
  var tokens = highContrast ? id.tokens.highContrast() : id.tokens;
  tokens = tokens.copyWith(look: tokens.look.copyWith(density: density.visual));
  if (!backdrop) tokens = tokens.copyWith(clearBackdrop: true);
  final onDanger = _readableOn(tokens.danger, tokens);
  final scheme = ColorScheme(
    brightness: id.brightness,
    primary: tokens.accent,
    onPrimary: tokens.onAccent,
    primaryContainer: tokens.raised,
    onPrimaryContainer: tokens.text,
    secondary: tokens.accent,
    onSecondary: tokens.onAccent,
    secondaryContainer: tokens.raised,
    onSecondaryContainer: tokens.text,
    tertiary: tokens.success,
    onTertiary: _readableOn(tokens.success, tokens),
    tertiaryContainer: Color.alphaBlend(
      tokens.success.withValues(alpha: 0.18),
      tokens.surface,
    ),
    onTertiaryContainer: tokens.text,
    error: tokens.danger,
    onError: onDanger,
    errorContainer: Color.alphaBlend(
      tokens.danger.withValues(alpha: 0.18),
      tokens.surface,
    ),
    onErrorContainer: tokens.text,
    surface: tokens.surface,
    onSurface: tokens.text,
    surfaceDim: tokens.bg,
    surfaceBright: tokens.raised,
    surfaceContainerLowest: tokens.bg,
    surfaceContainerLow: tokens.surface,
    surfaceContainer: tokens.raised,
    surfaceContainerHigh: tokens.raised,
    surfaceContainerHighest: tokens.raised,
    onSurfaceVariant: tokens.muted,
    outline: tokens.muted,
    outlineVariant: tokens.border,
    shadow: const Color(0xFF000000),
    scrim: const Color(0xFF000000),
    inverseSurface: tokens.text,
    onInverseSurface: tokens.bg,
    inversePrimary: tokens.accent,
    surfaceTint: const Color(0x00000000),
  );
  // Cards and panels have neutral edges: accent edges and glow mark only the selection and
  // the primary action.
  final rounded = RoundedRectangleBorder(
    borderRadius: BorderRadius.circular(tokens.radius),
    side: BorderSide(color: tokens.border),
  );
  final buttonShape = RoundedRectangleBorder(
    borderRadius: BorderRadius.circular(tokens.controlRadius),
  );
  final selectedShape = RoundedRectangleBorder(
    borderRadius: BorderRadius.circular(tokens.controlRadius),
    side: BorderSide(color: tokens.accent.withValues(alpha: 0.6)),
  );
  // The rail merges its label styles with no text theme, so they start from one.
  final labels = ThemeData(colorScheme: scheme).textTheme.labelMedium;
  return ThemeData(
    useMaterial3: true,
    colorScheme: scheme,
    scaffoldBackgroundColor: tokens.bg,
    canvasColor: tokens.surface,
    dividerColor: tokens.border,
    dividerTheme: DividerThemeData(color: tokens.border),
    cardTheme: CardThemeData(
      color: tokens.surface,
      margin: EdgeInsets.zero,
      elevation: 0,
      shape: rounded,
    ),
    appBarTheme: AppBarTheme(
      backgroundColor: tokens.surface,
      foregroundColor: tokens.text,
      surfaceTintColor: const Color(0x00000000),
      shape: Border(bottom: BorderSide(color: tokens.border)),
    ),
    navigationRailTheme: NavigationRailThemeData(
      backgroundColor: tokens.surface,
      indicatorColor: tokens.selectedFill,
      indicatorShape: selectedShape,
      selectedIconTheme: IconThemeData(color: tokens.accent),
      unselectedIconTheme: IconThemeData(color: tokens.muted),
      selectedLabelTextStyle: labels?.copyWith(color: tokens.accent),
      unselectedLabelTextStyle: labels?.copyWith(color: tokens.muted),
    ),
    navigationDrawerTheme: NavigationDrawerThemeData(
      backgroundColor: tokens.surface,
      indicatorColor: tokens.selectedFill,
      indicatorShape: selectedShape,
      tileHeight: 60,
    ),
    // Primary buttons are the accent gradient with `bg` text; disabled ones are flat.
    filledButtonTheme: FilledButtonThemeData(
      style: ButtonStyle(
        shape: WidgetStatePropertyAll(buttonShape),
        backgroundColor: WidgetStateProperty.resolveWith(
          (states) => states.contains(WidgetState.disabled)
              ? tokens.raised
              : tokens.accent,
        ),
        foregroundColor: WidgetStateProperty.resolveWith(
          (states) => states.contains(WidgetState.disabled)
              ? tokens.muted
              : tokens.onAccent,
        ),
        backgroundBuilder: (context, states, child) =>
            states.contains(WidgetState.disabled)
            ? child!
            : DecoratedBox(
                decoration: BoxDecoration(
                  borderRadius: BorderRadius.circular(tokens.controlRadius),
                  gradient: LinearGradient(
                    begin: Alignment.topCenter,
                    end: Alignment.bottomCenter,
                    colors: tokens.accentGradient,
                  ),
                  boxShadow: tokens.glow(tokens.accent, radius: 10),
                ),
                child: child,
              ),
      ),
    ),
    // Ghost buttons: `text` on the page, outlined in `muted`.
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        foregroundColor: tokens.text,
        side: BorderSide(color: tokens.muted),
        shape: buttonShape,
      ),
    ),
    textButtonTheme: TextButtonThemeData(
      style: TextButton.styleFrom(
        foregroundColor: tokens.accent,
        shape: buttonShape,
      ),
    ),
    badgeTheme: BadgeThemeData(
      backgroundColor: tokens.danger,
      textColor: onDanger,
    ),
    chipTheme: ChipThemeData(
      backgroundColor: tokens.raised,
      side: BorderSide(color: tokens.border),
      // A chip's words replace the ambient style, so it names the family itself.
      labelStyle: Typography.material2021(platform: defaultTargetPlatform)
          .black
          .labelLarge!
          .copyWith(color: tokens.text, inherit: true),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(18)),
    ),
    progressIndicatorTheme: ProgressIndicatorThemeData(
      color: tokens.accent,
      linearTrackColor: tokens.border,
    ),
    drawerTheme: DrawerThemeData(backgroundColor: tokens.surface),
    dialogTheme: DialogThemeData(backgroundColor: tokens.surface),
    tabBarTheme: TabBarThemeData(
      labelColor: tokens.accent,
      unselectedLabelColor: tokens.muted,
      indicatorColor: tokens.accent,
      dividerColor: tokens.border,
    ),
    snackBarTheme: SnackBarThemeData(
      backgroundColor: tokens.text,
      contentTextStyle: TextStyle(color: tokens.bg),
    ),
    pageTransitionsTheme: reduceMotion
        ? PageTransitionsTheme(
            builders: {
              for (final platform in TargetPlatform.values)
                platform: const _InstantTransitions(),
            },
          )
        : const PageTransitionsTheme(),
    // caney's shell reads the look and its own measures from the theme: the selected entry is
    // `raised` washed with `accent`, as the rail always drew it.
    extensions: [
      tokens,
      tokens.look,
      ShellLook(
        rail: tokens.surface,
        bar: tokens.surface,
        selected: tokens.selectedFill,
        onSelected: tokens.text,
        iconRailWidth: ooIconRailWidth,
        railWidth: ooRailWidth,
        barHeight: 68,
        // The gold-bordered, glowing entry, the accent icon and the 44 px pitch the rail had.
        selectedDecoration: BoxDecoration(
          borderRadius: BorderRadius.circular(10),
          gradient: LinearGradient(
            colors: tokens.gradient(tokens.selectedFill, tokens.raised),
          ),
          border: Border.all(color: tokens.accent.withValues(alpha: 0.7)),
          boxShadow: tokens.glow(tokens.accent, radius: 10),
        ),
        selectedIcon: tokens.accent,
        railPadding: const EdgeInsets.fromLTRB(12, 4, 12, 16),
        // The rail's row height is caney's, by the density the person chose.
        rowGap: 4,
      ),
    ],
  );
}

/// Whichever of `bg`, `surface` and `text` reads best on [color].
Color _readableOn(Color color, OoTokens tokens) =>
    [tokens.bg, tokens.surface, tokens.text].reduce(
      (best, next) =>
          _contrast(next, color) > _contrast(best, color) ? next : best,
    );

double _contrast(Color a, Color b) {
  final la = a.computeLuminance();
  final lb = b.computeLuminance();
  return la > lb ? (la + 0.05) / (lb + 0.05) : (lb + 0.05) / (la + 0.05);
}

class _InstantTransitions extends PageTransitionsBuilder {
  const _InstantTransitions();

  @override
  Duration get transitionDuration => Duration.zero;

  @override
  Widget buildTransitions<T>(
    PageRoute<T> route,
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
    Widget child,
  ) => child;
}

/// A [MaterialApp] in the theme a person chose.
///
/// [themeId] is a stored preference ([ooThemePreference]): with [ooSystemTheme] the app
/// follows the operating system between Light and Night Ops. The system's high-contrast and
/// reduced-motion settings apply to every theme. It shows [home], or, given [routerConfig],
/// the pages of that router.
class OoMaterialApp extends StatelessWidget {
  const OoMaterialApp({
    required this.themeId,
    required this.backdrop,
    required this.title,
    this.home,
    this.routerConfig,
    this.around,
    super.key,
  }) : assert((home == null) != (routerConfig == null));

  final String themeId;
  final bool backdrop;
  final String title;
  final Widget? home;
  final RouterConfig<Object>? routerConfig;

  /// Wraps what the app shows, below its theme and above its Navigator: the place for what
  /// watches the whole window.
  final Widget Function(Widget child)? around;

  Widget _builder(BuildContext context, Widget? child) {
    final inner = _selectable(
      context,
      ShellWordsScope(
        words: OoSearchWords.instance,
        child: OoNoticeHost(
          main: around != null,
          child: child ?? const SizedBox.shrink(),
        ),
      ),
    );
    return around?.call(inner) ?? inner;
  }

  @override
  Widget build(BuildContext context) => ValueListenableBuilder<OoDensity>(
    valueListenable: OoTablePreferences.density,
    builder: _app,
  );

  Widget _app(BuildContext context, OoDensity density, Widget? _) {
    final highContrast = MediaQuery.maybeHighContrastOf(context) ?? false;
    final reduceMotion = MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final chosen = OoThemeId.byId(themeId);
    ThemeData theme(OoThemeId id) => ooTheme(
      id,
      highContrast: highContrast,
      reduceMotion: reduceMotion,
      backdrop: backdrop,
      density: density,
    );
    final themeMode = chosen == null ? ThemeMode.system : ThemeMode.light;
    final animation = reduceMotion ? Duration.zero : kThemeAnimationDuration;
    if (routerConfig case final routerConfig?) {
      return MaterialApp.router(
        title: title,
        debugShowCheckedModeBanner: false,
        theme: theme(chosen ?? OoThemeId.light),
        darkTheme: theme(chosen ?? OoThemeId.nightOps),
        themeMode: themeMode,
        themeAnimationDuration: animation,
        routerConfig: routerConfig,
        builder: _builder,
      );
    }
    return MaterialApp(
      title: title,
      debugShowCheckedModeBanner: false,
      theme: theme(chosen ?? OoThemeId.light),
      darkTheme: theme(chosen ?? OoThemeId.nightOps),
      themeMode: themeMode,
      themeAnimationDuration: animation,
      home: home,
      builder: _builder,
    );
  }

  /// One selection area per window, around every page and dialog, so any text can be copied
  /// and a drag can cross widgets. Text fields and the terminal keep their own selection. It
  /// sits above the Navigator, so it brings its own overlay for its handles and menu.
  static Widget _selectable(BuildContext context, Widget? child) =>
      Overlay.wrap(
        child: _OoSelectionArea(child: child ?? const SizedBox.shrink()),
      );
}

/// A [SelectionArea] whose focus node is skipped by focus traversal. The browser reports the
/// page's focus as soon as the engine starts, which can be after the first build and before
/// the first layout; the view then picks its first focus by reading every traversable node's
/// size, and the area's node, on a stack that has not been laid out, fails that read with
/// `RenderBox was not laid out`. A tap in the area still focuses it, so copying works.
class _OoSelectionArea extends StatefulWidget {
  const _OoSelectionArea({required this.child});

  final Widget child;

  @override
  State<_OoSelectionArea> createState() => _OoSelectionAreaState();
}

class _OoSelectionAreaState extends State<_OoSelectionArea> {
  final _focus = FocusNode(debugLabel: 'Selection area', skipTraversal: true);

  @override
  void dispose() {
    _focus.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) =>
      SelectionArea(focusNode: _focus, child: widget.child);
}
