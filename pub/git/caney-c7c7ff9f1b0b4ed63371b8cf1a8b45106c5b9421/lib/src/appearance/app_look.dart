import 'package:caney_core/caney_core.dart';
import 'package:material_ui/material_ui.dart';

import '../look/contrast.dart';
import '../look/look_tokens.dart';
import '../shell/wash.dart';
import 'basic_looks.dart';
import 'colors.dart';
import 'in_force.dart';
import 'look_json.dart';
import 'look_side.dart';
import 'theme.dart';

/// What [AppLook.branded] draws in place of the brand's accent on one look.
final class LookAccent {
  /// [light] on the light side, and on the dark one too unless [dark] is given.
  const LookAccent(Color this.light, {Color? dark}) : dark = dark ?? light;

  /// The look's own accent: none of the brand's.
  const LookAccent.own() : light = null, dark = null;

  /// Null for the look's own.
  final Color? light, dark;
}

/// A look: the app's colours, sizes and words, in a light side and a dark one. Which side is drawn is the mode's.
class AppLook {
  AppLook({
    required this.id,
    required this.label,
    required this.light,
    required this.dark,
    this.description,
    this.words,
    this.refine,
    this.brandable = true,
    this.componentThemes = true,
  });

  /// The look [json] describes, in the form [toJson] writes, with a word pack as `words` or `text`
  /// ([WordPack.parse]). [json] is an object, decoded or as text: a [FormatException] where it is none. Nothing else in
  /// it throws, as it may come from anywhere. What is missing comes from [base], and so does what a JSON does not
  /// say: fonts, scenes, extensions, [refine]. [id] is the look's in place of the text's. Of its words, empty texts and
  /// those caney says itself are left out, unless the app has [trustWords] of where it came from. [onUnknown] is told,
  /// by its path, each entry that is not known or whose value is not taken. What the look lacks in contrast is for
  /// `checkLook`.
  factory AppLook.fromJson(
    Object? json, {
    required AppLook base,
    String? id,
    bool trustWords = false,
    void Function(String path, Object? value)? onUnknown,
  }) => lookFromJson(
    json,
    base,
    id: id,
    trustWords: trustWords,
    onUnknown: onUnknown,
  );

  /// A look made of one colour, on both sides.
  factory AppLook.fromSeed(String id, String label, Color seed) {
    LookSide side(Brightness brightness) {
      final tokens = LookTokens.fromScheme(
        ColorScheme.fromSeed(seedColor: seed, brightness: brightness),
      );
      return _withAccent(LookSide(tokens: tokens), tokens.accent);
    }

    return AppLook(
      id: id,
      label: label,
      light: side(Brightness.light),
      dark: side(Brightness.dark),
    );
  }

  /// What is stored; it never changes.
  final String id;

  /// The name a person reads, unless a word `look.<id>.name` says another.
  final String label;

  /// The key of the words for a line about the look, shown beside its name.
  final String? description;

  final LookSide light, dark;

  /// The words and symbols this look sets in place of the app's: any subset.
  final WordPack? words;

  /// Changes what [theme] made, its high contrast themes too: a colour set there undoes their contrast. Its extensions
  /// are caney's and the side's: keep them.
  final ThemeData Function(
    ThemeData theme,
    Brightness brightness, {
    required bool highContrast,
  })?
  refine;

  /// Whether [branded] changes the accent where the app names none for this look.
  final bool brandable;

  /// Whether [theme] sets the themes of Flutter's widgets. False for an app that has its own: the theme then has the
  /// colour scheme, the text, the sizes' density and the extensions, and what [refine] adds. A side's
  /// [LookContrast.componentThemes] says it for high contrast.
  final bool componentThemes;

  final _themes = <(Brightness, bool), ThemeData>{};

  LookSide side(Brightness brightness) =>
      brightness == Brightness.dark ? dark : light;

  /// The whole theme of a side; the same one each time it is asked for.
  ThemeData theme(Brightness brightness, {bool highContrast = false}) =>
      _themes[(brightness, highContrast)] ??= _theme(brightness, highContrast);

  ThemeData _theme(Brightness brightness, bool highContrast) {
    final drawn = highContrast ? _inContrast(brightness) : side(brightness);
    final inContrast = highContrast
        ? side(brightness).highContrast?.componentThemes
        : null;
    var theme = lookTheme(
      drawn,
      brightness,
      strict: highContrast || drawn.strict,
      componentThemes: inContrast ?? componentThemes,
    );
    theme =
        refine?.call(theme, brightness, highContrast: highContrast) ?? theme;
    return theme.copyWith(
      extensions: [
        ...theme.extensions.values,
        LookInForce(this, highContrast: highContrast),
        if (drawn.scene case final scene?) LookSceneOf(scene, drawn.tokens),
      ],
    );
  }

  LookSide _inContrast(Brightness brightness) {
    final own = side(brightness);
    final change = own.highContrast;
    final plain = BasicLooks.contrast.side(brightness);
    final tokens =
        change?.tokens ??
        // The look's plate, and none where it has none.
        platedAs(
          plain.tokens.copyWith(
            radius: own.tokens.radius,
            controlRadius: own.tokens.controlRadius,
            gap: own.tokens.gap,
            padding: own.tokens.padding,
            density: own.tokens.density,
          ),
          own.tokens.plate,
        );
    var shell = change?.shell;
    if (shell == null) {
      final colours = change?.tokens == null
          ? plain.shellLook
          : strictShell(tokens);
      final sizes = own.shellLook;
      shell = colours.copyWith(
        iconRailWidth: sizes.iconRailWidth,
        namedRailWidth: sizes.namedRailWidth,
        railWidth: sizes.railWidth,
        barHeight: sizes.barHeight,
        railPadding: sizes.railPadding,
        rowHeight: sizes.rowHeight,
        rowGap: sizes.rowGap,
        toolIconSize: sizes.toolIconSize,
        briefPadding: sizes.briefPadding,
      );
    }
    return LookSide(
      tokens: tokens,
      shell: shell,
      extensions: change?.extensions ?? own.extensions,
      fontFamily: own.fontFamily,
      fontFamilyFallback: own.fontFamilyFallback,
      scene: change?.scene,
    );
  }

  /// This look with the brand's accent on each side, moved where it would not read; the look itself where there is
  /// nothing to change. [accent] is drawn in place of the brand's, on a look that is not [brandable] too.
  AppLook branded(AppBrand brand, {LookAccent? accent}) {
    Color? colour(int? value) => value == null ? null : Color(value);
    final (onLight, onDark) = accent != null
        ? (
            accent.light?.withValues(alpha: 1),
            accent.dark?.withValues(alpha: 1),
          )
        : brandable
        ? (colour(brand.accent), colour(brand.accentOnDark))
        : (null, null);
    if (onLight == null && onDark == null) return this;
    return AppLook(
      id: id,
      label: label,
      description: description,
      words: words,
      refine: refine,
      brandable: brandable,
      componentThemes: componentThemes,
      light: onLight == null ? light : _withAccent(light, onLight),
      dark: onDark == null ? dark : _withAccent(dark, onDark),
    );
  }

  /// The look as plain values, in a fixed order, for what draws it without Flutter.
  Map<String, Object?> toJson() => {
    'id': id,
    'label': label,
    'description': ?description,
    'light': _sideJson(light),
    'dark': _sideJson(dark),
  };
}

/// [side] with the brand's [accent]: as given where it reads, else moved; the side's own colours give way to it.
LookSide _withAccent(LookSide side, Color accent) {
  final tokens = side.tokens;
  final shell = side.shellLook;
  Color wash(Color accent) => usualWash(tokens.copyWith(accent: accent));
  final brightness = ThemeData.estimateBrightnessForColor(tokens.bg);
  final minimum = side.strict ? 7.0 : 4.5;
  Color reading(Color accent) => readingWash(
    tokens.copyWith(accent: accent),
    onSelected: shell.onSelected,
    minimum: minimum,
  );
  // A selected ground that was the accent's wash follows the new accent; one of the side's own stays. Compared as
  // `toJson` writes a colour, so that a look read back is still washed.
  final ground = shell.selected.toARGB32();
  final washed =
      side.shell == null ||
      ground == wash(tokens.accent).toARGB32() ||
      ground == reading(tokens.accent).toARGB32();
  final solid = [
    tokens.bg,
    tokens.surface,
    tokens.raised,
    shell.rail,
    shell.bar,
  ];
  Color row(Color selected) => Color.alphaBlend(selected, shell.rail);
  List<Color> grounds(Color accent) {
    final selected = row(washed ? wash(accent) : shell.selected);
    return [...solid, selected, underPointer(selected, brightness)];
  }

  // Where no colour reads on all of them, the brand's stays and `checkLook` names the ground.
  final bar = Color.alphaBlend(
    overPicture(tokens.raised),
    const Color(0xFFFFFFFF),
  );
  final moved =
      readable(
        accent,
        grounds,
        minimum: minimum,
        also: (of) =>
            brightness == Brightness.light || contrastRatio(of, bar) >= 4.5,
      ) ??
      accent;

  // A bright accent's wash can take the quiet text's contrast away: then the wash is thinner, not the accent other.
  final selected = washed ? reading(moved) : shell.selected;

  // Null, for a side with no focus colour of its own or none that can ring, leaves the tokens' as it is.
  final focus = hasOwnFocus(tokens)
      ? _ringApart(tokens.focus, moved, [
          ...solid,
          row(selected),
        ], side.strict ? 7 : 3)
      : null;
  return side.copyWith(
    tokens: tokens.copyWith(
      accent: moved,
      onAccent: readingOn(moved),
      focus: focus,
    ),
    // A side with no shell of its own derives the same wash from its new tokens.
    shell: washed && side.shell != null
        ? shell.copyWith(selected: selected)
        : side.shell,
  );
}

/// [focus] where it rings at [minimum] on every one of [grounds] and is not taken for [accent]; else moved until it
/// does, in lightness first and then in hue; null where no colour does.
Color? _ringApart(
  Color focus,
  Color accent,
  List<Color> grounds,
  double minimum,
) {
  final own = HSLColor.fromColor(focus);
  for (final turn in const [
    0,
    30,
    -30,
    60,
    -60,
    90,
    -90,
    120,
    -120,
    150,
    -150,
    180,
  ]) {
    final found = readable(
      turn == 0 ? focus : own.withHue((own.hue + turn) % 360).toColor(),
      (_) => grounds,
      minimum: minimum,
      also: (of) => !lookAlike(of, accent),
    );
    if (found != null) return found;
  }
  return null;
}

String _hex(Color colour) {
  final argb = colour.toARGB32().toRadixString(16).padLeft(8, '0');
  return '#${(argb.startsWith('ff') ? argb.substring(2) : argb).toUpperCase()}';
}

Map<String, Object?> _sideJson(LookSide side) {
  final tokens = side.tokens;
  final shell = side.shellLook;
  return {
    'colors': {
      'bg': _hex(tokens.bg),
      'surface': _hex(tokens.surface),
      'raised': _hex(tokens.raised),
      'border': _hex(tokens.border),
      'text': _hex(tokens.text),
      'muted': _hex(tokens.muted),
      'accent': _hex(tokens.accent),
      'onAccent': _hex(tokens.onAccent),
      'success': _hex(tokens.success),
      'warning': _hex(tokens.warning),
      'danger': _hex(tokens.danger),
      'focus': _hex(tokens.focus),
      'scrim': _hex(tokens.scrim),
      'onScrim': _hex(tokens.onScrim),
      if (tokens.plate case final plate?) 'plate': _hex(plate),
    },
    'shell': {
      'rail': _hex(shell.rail),
      'bar': _hex(shell.bar),
      'selected': _hex(shell.selected),
      'onSelected': _hex(shell.onSelected),
      if (shell.selectedIcon case final icon?) 'selectedIcon': _hex(icon),
    },
    'sizes': {
      'radius': tokens.radius,
      'controlRadius': tokens.controlRadius,
      'gap': tokens.gap,
      'padding': tokens.padding,
      'iconRailWidth': shell.iconRailWidth,
      'namedRailWidth': shell.namedRailWidth,
      'railWidth': shell.railWidth,
      'barHeight': shell.barHeight,
      'rowHeight': ?shell.rowHeight,
      'rowGap': shell.rowGap,
      'toolIconSize': ?shell.toolIconSize,
    },
    'density': switch (ownDensity(tokens)) {
      null => 'adaptive',
      final density => {
        'horizontal': density.horizontal,
        'vertical': density.vertical,
      },
    },
    'strict': side.strict,
  };
}
