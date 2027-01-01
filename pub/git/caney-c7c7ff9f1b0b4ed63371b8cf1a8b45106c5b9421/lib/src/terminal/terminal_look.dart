import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

/// The font and colours of a terminal, an extension of the app's theme. [dark] where the theme has none.
///
/// The font has letters of one width. A browser page has `monospace` where it starts with `caneyStart({ monospace: true })`
/// (tool/web/FONTS.md); another face is declared in the app's `pubspec.yaml`, regular and bold, and named here.
@immutable
class TerminalLook extends ThemeExtension<TerminalLook> {
  const TerminalLook({
    this.fontFamily = 'monospace',
    this.fontFamilyFallback = systemFonts,
    required this.background,
    required this.foreground,
    required this.cursor,
    required this.selection,
    required this.colors,
  });

  final String fontFamily;

  /// Tried in turn for a character [fontFamily] does not have.
  final List<String> fontFamilyFallback;

  final Color background;
  final Color foreground;
  final Color cursor;

  /// Drawn under the selected text.
  final Color selection;

  /// Black, red, green, yellow, blue, magenta, cyan and white, then the bright ones.
  final List<Color> colors;

  /// The monospace faces of the systems, then those with Chinese, Japanese, Korean, pictures and symbols.
  static const systemFonts = [
    'SF Mono',
    'Menlo',
    'Cascadia Mono',
    'Consolas',
    'Liberation Mono',
    'DejaVu Sans Mono',
    'Noto Sans Mono CJK SC',
    'Noto Sans Mono CJK TC',
    'Noto Sans Mono CJK KR',
    'Noto Sans Mono CJK JP',
    'Apple Color Emoji',
    'Segoe UI Emoji',
    'Noto Color Emoji',
    'Segoe UI Symbol',
    'Noto Sans Symbols',
    'monospace',
  ];

  static const dark = TerminalLook(
    background: Color(0xff1e1e1e),
    foreground: Color(0xffcccccc),
    cursor: Color(0xffaeafad),
    selection: Color(0xff3a5f86),
    colors: [
      Color(0xff000000),
      Color(0xffcd3131),
      Color(0xff0dbc79),
      Color(0xffe5e510),
      Color(0xff2472c8),
      Color(0xffbc3fbc),
      Color(0xff11a8cd),
      Color(0xffe5e5e5),
      Color(0xff666666),
      Color(0xfff14c4c),
      Color(0xff23d18b),
      Color(0xfff5f543),
      Color(0xff3b8eea),
      Color(0xffd670d6),
      Color(0xff29b8db),
      Color(0xffffffff),
    ],
  );

  /// A program lays its default text on these colours as well as writing with them, so all but the two blacks read on
  /// [background] and under [foreground], 4.5 to 1 each: that leaves one lightness, and needs a foreground of black.
  static const light = TerminalLook(
    background: Color(0xffffffff),
    foreground: Color(0xff000000),
    cursor: Color(0xff555555),
    selection: Color(0xffadd6ff),
    colors: [
      Color(0xff000000),
      Color(0xffd34040),
      Color(0xff128812),
      Color(0xff8a740b),
      Color(0xff1274de),
      Color(0xffd011c7),
      Color(0xff0d7fa0),
      Color(0xff757575),
      Color(0xff666666),
      Color(0xffe32727),
      Color(0xff018900),
      Color(0xff887500),
      Color(0xff0071ed),
      Color(0xffd000d0),
      Color(0xff00809c),
      Color(0xff767676),
    ],
  );

  static TerminalLook of(BuildContext context) =>
      Theme.of(context).extension<TerminalLook>() ?? dark;

  @override
  TerminalLook copyWith({
    String? fontFamily,
    List<String>? fontFamilyFallback,
    Color? background,
    Color? foreground,
    Color? cursor,
    Color? selection,
    List<Color>? colors,
  }) => TerminalLook(
    fontFamily: fontFamily ?? this.fontFamily,
    fontFamilyFallback: fontFamilyFallback ?? this.fontFamilyFallback,
    background: background ?? this.background,
    foreground: foreground ?? this.foreground,
    cursor: cursor ?? this.cursor,
    selection: selection ?? this.selection,
    colors: colors ?? this.colors,
  );

  @override
  TerminalLook lerp(TerminalLook? other, double t) {
    if (other == null || identical(other, this)) return this;
    Color mix(Color a, Color b) => Color.lerp(a, b, t)!;
    final nearer = t < .5 ? this : other;
    return TerminalLook(
      fontFamily: nearer.fontFamily,
      fontFamilyFallback: nearer.fontFamilyFallback,
      background: mix(background, other.background),
      foreground: mix(foreground, other.foreground),
      cursor: mix(cursor, other.cursor),
      selection: mix(selection, other.selection),
      colors: [
        for (final (at, color) in colors.indexed) mix(color, other.colors[at]),
      ],
    );
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is TerminalLook &&
          other.fontFamily == fontFamily &&
          listEquals(other.fontFamilyFallback, fontFamilyFallback) &&
          other.background == background &&
          other.foreground == foreground &&
          other.cursor == cursor &&
          other.selection == selection &&
          listEquals(other.colors, colors);

  @override
  int get hashCode => Object.hash(
    fontFamily,
    Object.hashAll(fontFamilyFallback),
    background,
    foreground,
    cursor,
    selection,
    Object.hashAll(colors),
  );
}
