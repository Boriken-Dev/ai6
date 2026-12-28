import 'package:caney/appearance.dart';
import 'package:caney/shell.dart' show ShellLook;
import 'package:caney/sign_in.dart' show contrastRatio;
import 'package:flutter/foundation.dart' show defaultTargetPlatform;
import 'package:material_ui/material_ui.dart';

import '../widgets/oo_data_table.dart' show OoDensity, OoTablePreferences;
import 'oo_decor.dart' show OoWordmark;
import 'oo_tokens.dart';

/// The app's name and mark. It carries no accent: a brand's accent takes the place of every look's.
const ooBrand = AppBrand(
  name: 'Outer Office',
  shortName: 'OO',
  mark: FittedBox(fit: BoxFit.scaleDown, child: OoWordmark(size: 34)),
);

/// The labelled rail's width, in logical pixels.
const double ooRailWidth = 226;

/// The icon rail's width, in logical pixels.
const double ooIconRailWidth = 72;

/// The looks, the default first, with the rows of [density] and, without [wallpaper], no art. The
/// same two give the same looks, so a theme is built once.
List<AppLook> ooLooks({
  OoDensity density = OoDensity.comfortable,
  bool wallpaper = true,
}) => _looks[(density, wallpaper)] ??= [
  for (final (:id, :label, :light, :dark) in _kinds)
    AppLook(
      id: id,
      label: label,
      description: 'look.$id.line',
      light: _side(light.$1, light.$2, density, wallpaper),
      dark: _side(dark.$1, dark.$2, density, wallpaper),
      componentThemes: false,
      refine: _refine,
    ),
  AppLook(
    id: BasicLooks.contrast.id,
    label: BasicLooks.contrast.label,
    description: 'look.contrast.line',
    brandable: false,
    light: _contrast(BasicLooks.contrast.light, ooOfficeLight, density),
    dark: _contrast(BasicLooks.contrast.dark, ooOfficeDark, density),
    componentThemes: false,
    refine: _refine,
  ),
];

final _looks = <(OoDensity, bool), List<AppLook>>{};

/// Each look's two sides, with the ground of a selected row: the nearest to the accent's wash that
/// quiet text and the accent still read on under the pointer.
const _kinds = [
  (
    id: 'office',
    label: 'Office',
    light: (ooOfficeLight, Color(0xFFECFBFF)),
    dark: (ooOfficeDark, Color(0xFF2F3A3B)),
  ),
  (
    id: 'dossier',
    label: 'Dossier',
    light: (ooDossierLight, Color(0xFFECDEC4)),
    dark: (ooDossierDark, Color(0xFF533533)),
  ),
  (
    id: 'black-ops',
    label: 'Black Ops',
    light: (ooBlackOpsLight, Color(0xFFDCE5EE)),
    dark: (ooBlackOpsDark, Color(0xFF30313A)),
  ),
  (
    id: 'red-file',
    label: 'Red File',
    light: (ooRedFileLight, Color(0xFFF5DBD6)),
    dark: (ooRedFileDark, Color(0xFF3B0316)),
  ),
];

/// The line about each look.
const _words = WordPack(
  defaultLanguage: 'en',
  strings: {
    'en': {
      'look.office.line': 'Clear daylight, or navy and warm gold',
      'look.dossier.line': 'Paper in brown ink, or evening plum and copper',
      'look.black-ops.line': 'Quiet greys, or quiet charcoal',
      'look.red-file.line': 'Restrained crimson on white paper, or in the dark',
      'look.contrast.line': 'Black, white and strong colours',
    },
  },
);

LookSide _side(
  OoTokens tokens,
  Color selected,
  OoDensity density,
  bool wallpaper,
) {
  final look = tokens.look.copyWith(density: density.visual);
  return LookSide(
    tokens: look,
    shell: _shell(ShellLook.fromLook(look)).copyWith(selected: selected),
    extensions: [wallpaper ? tokens : tokens.copyWith(clearBackdrop: true)],
    highContrast: LookContrast(extensions: [tokens.plain]),
  );
}

/// A side of caney's `contrast` with the shell's sizes and the chart colours of [series].
LookSide _contrast(LookSide side, OoTokens series, OoDensity density) {
  final look = side.tokens.copyWith(density: density.visual);
  return side.copyWith(
    tokens: look,
    shell: _shell(ShellLook.fromLook(look)),
    extensions: [OoTokens.on(look, series: series.series, decorated: false)],
  );
}

ShellLook _shell(ShellLook shell) => shell.copyWith(
  iconRailWidth: ooIconRailWidth,
  railWidth: ooRailWidth,
  barHeight: 68,
  railPadding: const EdgeInsets.fromLTRB(12, 4, 12, 16),
  rowGap: 4,
);

/// Outer Office's own themes of Flutter's widgets, in the colours of the side in force. What has none here is Material's
/// own in the scheme's colours: icons, rows, fields and segments.
ThemeData _refine(
  ThemeData theme,
  Brightness brightness, {
  required bool highContrast,
}) {
  final look = theme.extension<LookTokens>()!;
  final tokens = theme.extension<OoTokens>()!.copyWith(look: look);
  final shape = RoundedRectangleBorder(
    borderRadius: BorderRadius.circular(tokens.controlRadius),
  );
  final card = RoundedRectangleBorder(
    borderRadius: BorderRadius.circular(tokens.radius),
    side: BorderSide(color: tokens.border),
  );
  final menu = shape.copyWith(side: BorderSide(color: tokens.border));
  return theme.copyWith(
    // Cards and panels are `surface`, what is raised on them `raised`: accent edges and glow mark
    // only the selection and the primary action.
    colorScheme: theme.colorScheme.copyWith(
      surface: tokens.surface,
      surfaceContainerLow: tokens.surface,
      surfaceContainer: tokens.raised,
      surfaceContainerHighest: tokens.raised,
      primaryContainer: tokens.raised,
      secondaryContainer: tokens.raised,
      tertiary: tokens.success,
      onTertiary: ooReadableOn(tokens.success, tokens),
      tertiaryContainer: Color.alphaBlend(
        tokens.success.withValues(alpha: 0.18),
        tokens.surface,
      ),
    ),
    canvasColor: tokens.surface,
    dividerColor: tokens.border,
    dividerTheme: DividerThemeData(color: tokens.border),
    cardTheme: CardThemeData(
      color: tokens.surface,
      margin: EdgeInsets.zero,
      elevation: 0,
      shape: card,
    ),
    appBarTheme: AppBarThemeData(
      backgroundColor: tokens.surface,
      foregroundColor: tokens.text,
      surfaceTintColor: Colors.transparent,
      shape: Border(bottom: BorderSide(color: tokens.border)),
    ),
    drawerTheme: DrawerThemeData(backgroundColor: tokens.surface),
    // Dialogs and menus have an edge: in high contrast their ground is hardly another than the page's.
    dialogTheme: DialogThemeData(backgroundColor: tokens.surface, shape: card),
    popupMenuTheme: PopupMenuThemeData(shape: menu),
    menuTheme: MenuThemeData(
      style: MenuStyle(shape: WidgetStatePropertyAll(menu)),
    ),
    snackBarTheme: SnackBarThemeData(
      backgroundColor: tokens.text,
      contentTextStyle: TextStyle(color: tokens.bg),
    ),
    // Primary buttons are the accent gradient; disabled ones are flat.
    filledButtonTheme: FilledButtonThemeData(
      style: ButtonStyle(
        shape: WidgetStatePropertyAll(shape),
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
        shape: shape,
      ),
    ),
    textButtonTheme: TextButtonThemeData(
      style: TextButton.styleFrom(foregroundColor: tokens.accent, shape: shape),
    ),
    badgeTheme: BadgeThemeData(
      backgroundColor: tokens.danger,
      textColor: ooReadableOn(tokens.danger, tokens),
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
    tabBarTheme: TabBarThemeData(
      labelColor: tokens.accent,
      unselectedLabelColor: tokens.muted,
      indicatorColor: tokens.accent,
      dividerColor: tokens.border,
    ),
    // The look's density is the tables', the rail's and the panels', not that of Material's widgets.
    visualDensity: VisualDensity.adaptivePlatformDensity,
    extensions: [
      ...theme.extensions.values,
      tokens,
      // The rail's own entry: gold-edged and glowing, its icon in the accent.
      theme.extension<ShellLook>()!.copyWith(
        selectedDecoration: BoxDecoration(
          borderRadius: BorderRadius.circular(10),
          gradient: LinearGradient(
            colors: tokens.gradient(tokens.selectedFill, tokens.raised),
          ),
          border: Border.all(color: tokens.accent.withValues(alpha: 0.7)),
          boxShadow: tokens.glow(tokens.accent, radius: 10),
        ),
        selectedIcon: tokens.accent,
      ),
    ],
  );
}

/// Whichever of `bg`, `surface` and `text` reads best on [color].
Color ooReadableOn(Color color, OoTokens tokens) =>
    [tokens.bg, tokens.surface, tokens.text].reduce(
      (best, next) =>
          contrastRatio(next, color) > contrastRatio(best, color) ? next : best,
    );

/// The looks, what the person chose of them, and the two settings that change how they are drawn:
/// the wallpaper and the density of tables.
class OoAppearance extends Appearance {
  /// [onChosen] is told the keys of `[oo.appearance]` a person's choice sets, to keep.
  OoAppearance({super.choice, this._wallpaper = true, this.onChosen})
    : super(
        looks: ooLooks(
          density: OoTablePreferences.density.value,
          wallpaper: _wallpaper,
        ),
        brand: ooBrand,
        words: _words,
      ) {
    OoTablePreferences.density.addListener(_offer);
  }

  final void Function(Map<String, String> chosen)? onChosen;
  bool _wallpaper;

  /// Whether the wallpaper is painted where one may be.
  bool get wallpaper => _wallpaper;

  set wallpaper(bool on) {
    if (on == _wallpaper) return;
    _wallpaper = on;
    _offer();
  }

  void _offer() => looks = ooLooks(
    density: OoTablePreferences.density.value,
    wallpaper: _wallpaper,
  );

  @override
  void choose({String? look, ThemeMode? mode, String? language}) {
    final before = choice;
    super.choose(look: look, mode: mode);
    if (choice != before) onChosen?.call({'look': ?look, 'mode': ?mode?.name});
  }

  @override
  void dispose() {
    OoTablePreferences.density.removeListener(_offer);
    super.dispose();
  }
}
