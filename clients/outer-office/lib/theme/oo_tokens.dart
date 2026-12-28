import 'package:caney/look.dart';
import 'package:material_ui/material_ui.dart';

import 'oo_art.dart';

/// How a side redraws its hero art in its own colours.
enum OoArtTint {
  /// As drawn.
  none,

  /// A dark, mostly blue-grey picture: its darkest parts become `surface`, its brightest
  /// `accent`.
  night,

  /// [night] at a lower gain: the lines stay nearer `surface`.
  quiet,

  /// A light paper picture (the paper hero): the paper becomes `surface`, its darkest lines
  /// `muted`.
  paper,
}

/// A side's wallpaper: its one drawing's colours (`assets/backdrops/wallpaper.svg`), each read
/// from the picture the drawing replaced.
@immutable
class OoWallpaper {
  const OoWallpaper({
    required this.centre,
    required this.middle,
    required this.edge,
    required this.grid,
    required this.circle,
    required this.line,
    required this.ring,
    required this.dot,
    required this.rule,
    required this.label,
  });

  /// The background's radial gradient, from its brightest point out.
  final Color centre;
  final Color middle;
  final Color edge;

  /// The fine grid, the large circles, the graph's lines, the rings around its nodes and their
  /// dots.
  final Color grid;
  final Color circle;
  final Color line;
  final Color ring;
  final Color dot;

  /// The label's rule and text.
  final Color rule;
  final Color label;

  /// Every colour it paints, for the panel contrast test.
  List<Color> get colours => [
    centre,
    middle,
    edge,
    grid,
    circle,
    line,
    ring,
    dot,
    rule,
    label,
  ];
}

/// The opacity of the `surface` panel that holds text over art (`OoBackdrop`).
const ooArtPanelOpacity = 0.92;

/// The colours of one side of an Outer Office look, read with [OoTokens.of].
///
/// The colours, radii and spacing are caney's [LookTokens], held as [look] and the same as the
/// theme's; what is Outer Office's own is the chart [series], the wallpaper, the hero art and
/// [decorated].
///
/// `border` separates surfaces and carries no meaning; everything a person must read uses
/// `text`, `muted`, `accent` or a status colour, each at least 4.5:1 on `bg`, `surface`
/// and `raised` (status colours on `surface`).
@immutable
class OoTokens extends ThemeExtension<OoTokens> {
  /// A side over [look] as it is.
  const OoTokens.on(
    this.look, {
    required this.series,
    this.backdrop,
    this.hero,
    this.heroTint = OoArtTint.none,
    this.decorated = true,
  });

  /// The shared colours, radii and spacing.
  final LookTokens look;

  Color get bg => look.bg;
  Color get surface => look.surface;
  Color get raised => look.raised;
  Color get text => look.text;
  Color get muted => look.muted;
  Color get accent => look.accent;
  Color get onAccent => look.onAccent;
  Color get border => look.border;
  Color get success => look.success;
  Color get warning => look.warning;
  Color get danger => look.danger;

  /// A card's corner radius.
  double get radius => look.radius;

  /// A button's and an entry's corner radius.
  double get controlRadius => look.controlRadius;

  /// Eight categorical colours for charts, in a fixed order, each at least 3:1 on
  /// `surface`. Neighbours, and the first colour beside any other (a pie's last slice
  /// touches its first), stay apart for people with red-green colour blindness too.
  final List<Color> series;

  /// The side's wallpaper, painted only by `OoBackdrop`; null when it has none or it is
  /// turned off.
  final OoWallpaper? backdrop;

  /// The art of the Overview's background map, painted only by `OoMapBackground`; null when it is turned off.
  final OoArt? hero;

  /// How [hero] is redrawn in this side's colours ([heroMatrix]).
  final OoArtTint heroTint;

  /// Whether ornament is drawn: glows, decorative gradients, the wallpaper and the hero
  /// art. False under high contrast ([plain]), where every one of them is flat.
  final bool decorated;

  /// Whether this is a dark side: light text on a dark background.
  bool get dark => bg.computeLuminance() < text.computeLuminance();

  /// The two stops of the accent gradient (primary buttons, the wordmark), top first: a
  /// step lighter than `accent` on a dark side and a step darker on a light one, so `bg`
  /// reads on both stops at least as well as on `accent`. Solid `accent` when not
  /// [decorated].
  List<Color> get accentGradient => !decorated
      ? [accent, accent]
      : dark
      ? [_lightness(accent, 0.1), accent]
      : [accent, _lightness(accent, -0.06)];

  /// A decorative gradient from [from] to [to], or solid [from] when not [decorated].
  List<Color> gradient(Color from, Color to) =>
      decorated ? [from, to] : [from, from];

  /// The duotone icon colours: the gradient's light and dark stops and the ink of details.
  ({Color hi, Color lo, Color ink}) get duotone => dark
      ? (
          hi: _lightness(accent, 0.12),
          lo: _lightness(accent, -0.14),
          ink: _setLightness(accent, 0.12),
        )
      : (
          hi: _lightness(accent, 0.24),
          lo: accent,
          ink: _setLightness(accent, 0.12),
        );

  /// The fill of a selected rail entry: `raised` washed with `accent`.
  Color get selectedFill =>
      Color.alphaBlend(accent.withValues(alpha: 0.16), raised);

  /// A soft glow of [color] around a selected entry or the primary action; none when not
  /// [decorated].
  List<BoxShadow> glow(Color color, {double radius = 8}) => !decorated
      ? const []
      : [
          BoxShadow(
            color: color.withValues(alpha: dark ? 0.45 : 0.3),
            blurRadius: radius,
          ),
        ];

  /// The 4x5 colour matrix that redraws [hero] as [heroTint] says, or null to draw it as
  /// it is.
  List<double>? get heroMatrix {
    // Rows map the picture's luminance (0-255) linearly from `low` at [from] to `high`
    // at [to], channel by channel.
    List<double> rows(Color from, Color to, double low, double high) {
      List<double> row(double a, double b) {
        final gain = (b - a) * 255 / (high - low);
        return [
          gain * 0.2126,
          gain * 0.7152,
          gain * 0.0722,
          0,
          a * 255 - gain * low,
        ];
      }

      return [
        ...row(from.r, to.r),
        ...row(from.g, to.g),
        ...row(from.b, to.b),
        0,
        0,
        0,
        1,
        0,
      ];
    }

    return switch (heroTint) {
      OoArtTint.none => null,
      OoArtTint.night => rows(surface, accent, 0, 255 / 1.6),
      OoArtTint.quiet => rows(surface, accent, 0, 255 / 0.9),
      OoArtTint.paper => rows(muted, surface, _paperLines, _paperTone),
    };
  }

  /// The tokens of the nearest theme.
  static OoTokens of(BuildContext context) =>
      Theme.of(context).extension<OoTokens>() ?? ooOfficeDark;

  /// These tokens with nothing [decorated] and no art, for high contrast.
  OoTokens get plain => OoTokens.on(look, series: series, decorated: false);

  /// The colour of a Mission or Run state; the state's name is always shown beside it.
  Color stateColor(String state) => switch (state) {
    'working' => success,
    'blocked' || 'held' || 'verifying' => warning,
    'stalled' || 'failed' || 'quarantined' => danger,
    'parked' => accent,
    _ => muted,
  };

  @override
  OoTokens copyWith({
    LookTokens? look,
    List<Color>? series,
    OoWallpaper? backdrop,
    OoArt? hero,
    bool? decorated,
    bool clearBackdrop = false,
  }) => OoTokens.on(
    look ?? this.look,
    series: series ?? this.series,
    backdrop: clearBackdrop ? null : backdrop ?? this.backdrop,
    hero: clearBackdrop ? null : hero ?? this.hero,
    heroTint: heroTint,
    decorated: decorated ?? this.decorated,
  );

  @override
  OoTokens lerp(OoTokens? other, double t) {
    if (other == null) return this;
    return OoTokens.on(
      look.lerp(other.look, t),
      series: [
        for (var i = 0; i < series.length && i < other.series.length; i++)
          Color.lerp(series[i], other.series[i], t)!,
      ],
      backdrop: t < 0.5 ? backdrop : other.backdrop,
      hero: t < 0.5 ? hero : other.hero,
      heroTint: t < 0.5 ? heroTint : other.heroTint,
      // A change into or out of high contrast draws no ornament on the way.
      decorated: decorated && other.decorated,
    );
  }
}

const _mapHero = OoArt([
  OoArtFile('assets/heroes/map-940.jpg', 940, 278),
  OoArtFile('assets/heroes/map-2560.jpg', 2560, 757),
  OoArtFile('assets/heroes/map-3840.jpg', 3840, 1136),
]);
const _skylineHero = OoArt([
  OoArtFile('assets/heroes/skyline-774.jpg', 774, 278),
  OoArtFile('assets/heroes/skyline-2560.jpg', 2560, 919),
  OoArtFile('assets/heroes/skyline-3840.jpg', 3840, 1379),
]);
const _paperHero = OoArt([
  OoArtFile('assets/heroes/paper-940.jpg', 940, 278),
  OoArtFile('assets/heroes/paper-1536.jpg', 1536, 454),
  OoArtFile('assets/heroes/paper-2560.jpg', 2560, 757),
  OoArtFile('assets/heroes/paper-3840.jpg', 3840, 1135),
]);

// The design kit's tokens. Where a kit colour fell below WCAG AA where text is drawn with
// it (`test/theme_test.dart`), only its HSL lightness moved, by the smallest 1% step that
// passes. The series take the accent first where it has enough chroma to name a series,
// then hues ordered so that neighbours differ in colour-blind simulations too.
const ooOfficeLight = OoTokens.on(
  LookTokens(
    bg: Color(0xFFF1F3F1),
    surface: Color(0xFFFFFFFF),
    raised: Color(0xFFEAF0F1),
    text: Color(0xFF152530),
    muted: Color(0xFF5C6F7B),
    accent: Color(0xFF2A6D84),
    border: Color(0xFFD4DFE2),
    success: Color(0xFF237A5C),
    warning: Color(0xFF946319),
    danger: Color(0xFFB7484E),
    onAccent: Color(0xFFF1F3F1),
    radius: 14,
    controlRadius: 10,
  ),
  backdrop: OoWallpaper(
    centre: Color(0xFFEFE9DB),
    middle: Color(0xFFECE6D9),
    edge: Color(0xFFE8E2D6),
    grid: Color(0xFFECE6D9),
    circle: Color(0xFFE5DFD1),
    line: Color(0xFFE4DED0),
    ring: Color(0xFFDBD6C8),
    dot: Color(0xFFB3997B),
    rule: Color(0xFFB3997B),
    label: Color(0xFFA79277),
  ),
  hero: _paperHero,
  series: [
    Color(0xFF3481E0), // blue
    Color(0xFFEB6834), // orange
    Color(0xFF026502), // green
    Color(0xFFD36992), // magenta
    Color(0xFF9F0117), // red
    Color(0xFF06A572), // aqua
    Color(0xFF7B289D), // purple
    Color(0xFFA56F00), // yellow
  ],
);

const ooOfficeDark = OoTokens.on(
  LookTokens(
    bg: Color(0xFF07111B),
    surface: Color(0xFF0D1C28),
    raised: Color(0xFF142A39),
    text: Color(0xFFF1E9D8),
    muted: Color(0xFF9BAEBB),
    accent: Color(0xFFD6A958),
    border: Color(0xFF24404E),
    success: Color(0xFF32C995),
    warning: Color(0xFFE9A845),
    danger: Color(0xFFD8595C),
    onAccent: Color(0xFF07111B),
    radius: 14,
    controlRadius: 10,
  ),
  backdrop: OoWallpaper(
    centre: Color(0xFF0B2230),
    middle: Color(0xFF091B29),
    edge: Color(0xFF06121D),
    grid: Color(0xFF0A1D2A),
    circle: Color(0xFF102432),
    line: Color(0xFF102432),
    ring: Color(0xFF172C39),
    dot: Color(0xFF806E46),
    rule: Color(0xFF806E46),
    label: Color(0xFF7D745E),
  ),
  hero: _mapHero,
  series: [
    Color(0xFFD6A958), // accent
    Color(0xFF3987E5), // blue
    Color(0xFFC44608), // orange
    Color(0xFFA298FE), // violet
    Color(0xFF069468), // aqua
    Color(0xFFA468C2), // purple
    Color(0xFF5BC5FA), // sky
    Color(0xFFD55181), // magenta
  ],
);

const ooDossierLight = OoTokens.on(
  LookTokens(
    bg: Color(0xFFE6D6BB),
    surface: Color(0xFFF5E8D2),
    raised: Color(0xFFFFF4DF),
    text: Color(0xFF30291F),
    muted: Color(0xFF635B4F),
    accent: Color(0xFF76582C),
    border: Color(0xFFC4AB85),
    success: Color(0xFF31684B),
    warning: Color(0xFF80521A),
    danger: Color(0xFF9F3D34),
    onAccent: Color(0xFFE6D6BB),
    radius: 14,
    controlRadius: 10,
  ),
  backdrop: OoWallpaper(
    centre: Color(0xFF554430),
    middle: Color(0xFF493B2A),
    edge: Color(0xFF362C22),
    grid: Color(0xFF4B3C2B),
    circle: Color(0xFF554634),
    line: Color(0xFF544534),
    ring: Color(0xFF5F4F3D),
    dot: Color(0xFF9F8453),
    rule: Color(0xFF9F8453),
    label: Color(0xFF9D8664),
  ),
  hero: _paperHero,
  heroTint: OoArtTint.paper,
  series: [
    Color(0xFF7A6DF5), // violet
    Color(0xFFD6551C), // orange
    Color(0xFF0B8C8C), // teal
    Color(0xFF9F0117), // red
    Color(0xFF02587C), // sky
    Color(0xFF689001), // lime
    Color(0xFFAB446E), // magenta
    Color(0xFF026502), // green
  ],
);

const ooDossierDark = OoTokens.on(
  LookTokens(
    bg: Color(0xFF180E17),
    surface: Color(0xFF281723),
    raised: Color(0xFF3A222D),
    text: Color(0xFFFFF0E0),
    muted: Color(0xFFC7AAB1),
    accent: Color(0xFFECAC70),
    border: Color(0xFF624048),
    success: Color(0xFF6DCCA5),
    warning: Color(0xFFF1BA69),
    danger: Color(0xFFEC616E),
    onAccent: Color(0xFF180E17),
    radius: 14,
    controlRadius: 10,
  ),
  backdrop: OoWallpaper(
    centre: Color(0xFF341E21),
    middle: Color(0xFF2A1A21),
    edge: Color(0xFF191421),
    grid: Color(0xFF2B1A22),
    circle: Color(0xFF342229),
    line: Color(0xFF342329),
    ring: Color(0xFF3C2B31),
    dot: Color(0xFF9A714C),
    rule: Color(0xFF9A714C),
    label: Color(0xFF957865),
  ),
  hero: _skylineHero,
  series: [
    Color(0xFFECAC70), // accent
    Color(0xFF3987E5), // blue
    Color(0xFF018059), // aqua
    Color(0xFFA298FE), // violet
    Color(0xFFD55181), // magenta
    Color(0xFF46B2E6), // sky
    Color(0xFF729405), // lime
    Color(0xFFA468C2), // purple
  ],
);

const ooBlackOpsLight = OoTokens.on(
  LookTokens(
    bg: Color(0xFFE4E7E9),
    surface: Color(0xFFF8F9FA),
    raised: Color(0xFFE9ECEE),
    text: Color(0xFF1B2126),
    muted: Color(0xFF57616A),
    accent: Color(0xFF33506B),
    border: Color(0xFFC6CCD1),
    success: Color(0xFF1F6B50),
    warning: Color(0xFF7F520E),
    danger: Color(0xFFA33B42),
    onAccent: Color(0xFFE4E7E9),
    radius: 14,
    controlRadius: 10,
  ),
  backdrop: OoWallpaper(
    centre: Color(0xFFDFE3E6),
    middle: Color(0xFFDBDFE2),
    edge: Color(0xFFD5DADE),
    grid: Color(0xFFDBDFE2),
    circle: Color(0xFFD2D7DB),
    line: Color(0xFFD1D6DA),
    ring: Color(0xFFC6CCD1),
    dot: Color(0xFF8F979E),
    rule: Color(0xFF8F979E),
    label: Color(0xFF878F96),
  ),
  hero: _paperHero,
  heroTint: OoArtTint.paper,
  series: [
    Color(0xFF3481E0), // blue
    Color(0xFFEB6834), // orange
    Color(0xFF026502), // green
    Color(0xFFD36992), // magenta
    Color(0xFF9F0117), // red
    Color(0xFF069468), // aqua
    Color(0xFF7B289D), // purple
    Color(0xFFA56F00), // yellow
  ],
);

const ooBlackOpsDark = OoTokens.on(
  LookTokens(
    bg: Color(0xFF080A0D),
    surface: Color(0xFF14191F),
    raised: Color(0xFF1E252E),
    text: Color(0xFFF0F2F2),
    muted: Color(0xFF9BA4AC),
    accent: Color(0xFFCBD1D0),
    border: Color(0xFF323941),
    success: Color(0xFF65C59D),
    warning: Color(0xFFE1B76C),
    danger: Color(0xFFDD6A6A),
    onAccent: Color(0xFF080A0D),
    radius: 14,
    controlRadius: 10,
  ),
  backdrop: OoWallpaper(
    centre: Color(0xFF12151C),
    middle: Color(0xFF0F1217),
    edge: Color(0xFF0B0C10),
    grid: Color(0xFF0F1217),
    circle: Color(0xFF16191E),
    line: Color(0xFF16191E),
    ring: Color(0xFF1D1F25),
    dot: Color(0xFF73767B),
    rule: Color(0xFF73767B),
    label: Color(0xFF797C81),
  ),
  hero: _mapHero,
  heroTint: OoArtTint.quiet,
  series: [
    Color(0xFF3987E5), // blue
    Color(0xFFD95926), // orange
    Color(0xFF4EC494), // aqua
    Color(0xFF9A6502), // yellow
    Color(0xFFF56E9C), // magenta
    Color(0xFF008300), // green
    Color(0xFFA5CF45), // lime
    Color(0xFFDE9FFE), // purple
  ],
);

// Red File has no wallpaper on either side.
const ooRedFileLight = OoTokens.on(
  LookTokens(
    bg: Color(0xFFF5EFEC),
    surface: Color(0xFFFFFDFB),
    raised: Color(0xFFF6ECEA),
    text: Color(0xFF2C1418),
    muted: Color(0xFF6C5257),
    accent: Color(0xFFB02A35),
    border: Color(0xFFE3D0CE),
    success: Color(0xFF286A4B),
    warning: Color(0xFF80520F),
    danger: Color(0xFF8C1F0E),
    onAccent: Color(0xFFF5EFEC),
    radius: 14,
    controlRadius: 10,
  ),
  hero: _paperHero,
  heroTint: OoArtTint.paper,
  series: [
    Color(0xFFB02A35), // accent
    Color(0xFF0B8C8C), // teal
    Color(0xFF7B289D), // purple
    Color(0xFFEB6834), // orange
    Color(0xFF2C2C2C), // ink
    Color(0xFF3481E0), // blue
    Color(0xFFA56F00), // yellow
    Color(0xFFD36992), // magenta
  ],
);

const ooRedFileDark = OoTokens.on(
  LookTokens(
    bg: Color(0xFF17090E),
    surface: Color(0xFF240F18),
    raised: Color(0xFF351725),
    text: Color(0xFFFCEDEF),
    muted: Color(0xFFC9A4AF),
    accent: Color(0xFFE65960),
    border: Color(0xFF622A3C),
    success: Color(0xFF5ECEA0),
    warning: Color(0xFFE6B04C),
    danger: Color(0xFFFF6C72),
    onAccent: Color(0xFF17090E),
    radius: 14,
    controlRadius: 10,
  ),
  hero: _mapHero,
  heroTint: OoArtTint.night,
  series: [
    Color(0xFFE65960), // accent
    Color(0xFF3987E5), // blue
    Color(0xFF59CE9D), // aqua
    Color(0xFF6557B7), // violet
    Color(0xFF50BBF0), // sky
    Color(0xFFE3B738), // gold
    Color(0xFF199E9E), // teal
    Color(0xFFDE9FFE), // purple
  ],
);

// The luminance (0-255) of the paper hero's darkest line and of its paper (the median).
const _paperLines = 70.0;
const _paperTone = 240.0;

/// [color] with its HSL lightness moved by [delta], kept within 0–1.
Color _lightness(Color color, double delta) {
  final hsl = HSLColor.fromColor(color);
  return hsl.withLightness((hsl.lightness + delta).clamp(0, 1)).toColor();
}

/// [color] at HSL [lightness], hue and saturation kept.
Color _setLightness(Color color, double lightness) =>
    HSLColor.fromColor(color).withLightness(lightness).toColor();
