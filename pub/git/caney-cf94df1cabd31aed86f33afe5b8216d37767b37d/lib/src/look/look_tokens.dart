import 'dart:ui' show lerpDouble;

import 'package:material_ui/material_ui.dart';

/// The semantic values a shell, widgets and an app's own theme draw from.
///
/// An app puts one in `ThemeData.extensions` (the `material_ui` `ThemeData`), or leaves it out and
/// [LookTokens.of] derives it from the theme's colour scheme. Text styles stay in the `TextTheme`.
@immutable
final class LookTokens extends ThemeExtension<LookTokens> {
  const LookTokens({
    required this.bg,
    required this.surface,
    required this.raised,
    required this.border,
    required this.text,
    required this.muted,
    required this.accent,
    required this.onAccent,
    required this.success,
    required this.warning,
    required this.danger,
    this.radius = 12,
    this.controlRadius = 8,
    this.gap = 16,
    this.padding = 12,
    VisualDensity? density,
  }) : _density = density; // ignore: prefer_initializing_formals (a named parameter cannot be private)

  /// The tokens of [scheme]: the page, a card on it, a control raised above the card, a hairline,
  /// the text, its quiet form, the accent and the text on it, and the error.
  ///
  /// `success` and `warning` are a green and an amber chosen by the scheme's brightness (dark
  /// ones on a light scheme, light ones on a dark scheme), because no scheme role means them and
  /// `tertiary` and `secondary` take any hue and miss 4.5:1 on some seeds.
  factory LookTokens.fromScheme(ColorScheme scheme) {
    final dark = scheme.brightness == Brightness.dark;
    return LookTokens(
      bg: scheme.surface,
      surface: scheme.surfaceContainerLow,
      raised: scheme.surfaceContainerHigh,
      border: scheme.outlineVariant,
      text: scheme.onSurface,
      muted: scheme.onSurfaceVariant,
      accent: scheme.primary,
      onAccent: scheme.onPrimary,
      success: dark ? const Color(0xFF7FD68F) : const Color(0xFF1B6B2F),
      warning: dark ? const Color(0xFFF2B866) : const Color(0xFF8A4F00),
      danger: scheme.error,
    );
  }

  /// The theme's own [LookTokens], else [LookTokens.fromScheme] of its colour scheme.
  static LookTokens of(BuildContext context) {
    final theme = Theme.of(context);
    return theme.extension<LookTokens>() ??
        LookTokens.fromScheme(theme.colorScheme);
  }

  /// The page, a card on it, and a control raised above the card.
  final Color bg, surface, raised;

  /// A hairline, the text, its quiet form, and the accent with the text on it.
  final Color border, text, muted, accent, onAccent;

  /// What worked, what needs a look, what failed.
  final Color success, warning, danger;

  /// The corner of a card or dialog, and of a field or button.
  final double radius, controlRadius;

  /// The space between blocks, and inside one, for the app's own layout: caney's pieces have room of their own.
  final double gap, padding;

  final VisualDensity? _density;

  /// How compact tool buttons, tab strips, panel bars and menus are: [VisualDensity.compact] for a pointer,
  /// [VisualDensity.standard] for a finger; [VisualDensity.adaptivePlatformDensity] when none was given.
  VisualDensity get density =>
      _density ?? VisualDensity.adaptivePlatformDensity;

  @override
  LookTokens copyWith({
    Color? bg,
    Color? surface,
    Color? raised,
    Color? border,
    Color? text,
    Color? muted,
    Color? accent,
    Color? onAccent,
    Color? success,
    Color? warning,
    Color? danger,
    double? radius,
    double? controlRadius,
    double? gap,
    double? padding,
    VisualDensity? density,
  }) => LookTokens(
    bg: bg ?? this.bg,
    surface: surface ?? this.surface,
    raised: raised ?? this.raised,
    border: border ?? this.border,
    text: text ?? this.text,
    muted: muted ?? this.muted,
    accent: accent ?? this.accent,
    onAccent: onAccent ?? this.onAccent,
    success: success ?? this.success,
    warning: warning ?? this.warning,
    danger: danger ?? this.danger,
    radius: radius ?? this.radius,
    controlRadius: controlRadius ?? this.controlRadius,
    gap: gap ?? this.gap,
    padding: padding ?? this.padding,
    density: density ?? _density,
  );

  @override
  LookTokens lerp(LookTokens? other, double t) {
    if (other == null) return this;
    Color mix(Color a, Color b) => Color.lerp(a, b, t)!;
    double number(double a, double b) => lerpDouble(a, b, t)!;
    return LookTokens(
      bg: mix(bg, other.bg),
      surface: mix(surface, other.surface),
      raised: mix(raised, other.raised),
      border: mix(border, other.border),
      text: mix(text, other.text),
      muted: mix(muted, other.muted),
      accent: mix(accent, other.accent),
      onAccent: mix(onAccent, other.onAccent),
      success: mix(success, other.success),
      warning: mix(warning, other.warning),
      danger: mix(danger, other.danger),
      radius: number(radius, other.radius),
      controlRadius: number(controlRadius, other.controlRadius),
      gap: number(gap, other.gap),
      padding: number(padding, other.padding),
      density: VisualDensity.lerp(density, other.density, t),
    );
  }

  @override
  bool operator ==(Object other) =>
      other is LookTokens &&
      other.bg == bg &&
      other.surface == surface &&
      other.raised == raised &&
      other.border == border &&
      other.text == text &&
      other.muted == muted &&
      other.accent == accent &&
      other.onAccent == onAccent &&
      other.success == success &&
      other.warning == warning &&
      other.danger == danger &&
      other.radius == radius &&
      other.controlRadius == controlRadius &&
      other.gap == gap &&
      other.padding == padding &&
      other._density == _density;

  @override
  int get hashCode => Object.hash(
    bg,
    surface,
    raised,
    border,
    text,
    muted,
    accent,
    onAccent,
    success,
    warning,
    danger,
    radius,
    controlRadius,
    gap,
    padding,
    _density,
  );
}
