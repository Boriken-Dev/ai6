import 'package:material_ui/material_ui.dart';

import '../look/look_tokens.dart';
import '../shell/shell_look.dart';
import '../shell/wash.dart';

/// Draws behind the place of the app called [place], still: nothing here moves or is pressed.
typedef LookScenePainter = void Function(
  Canvas canvas,
  Size size,
  String place,
  LookTokens tokens,
);

/// What a side of a look changes while the system asks for high contrast. What is null is: caney's high contrast
/// colours at the side's sizes, the side's own extensions, no scene, and the look's `componentThemes`.
@immutable
final class LookContrast {
  const LookContrast({
    this.tokens,
    this.shell,
    this.extensions,
    this.scene,
    this.componentThemes,
  });

  final LookTokens? tokens;
  final ShellLook? shell;
  final List<ThemeExtension<dynamic>>? extensions;
  final LookScenePainter? scene;

  /// `AppLook.componentThemes` in high contrast: true for an app with themes of its own that wants caney's there.
  final bool? componentThemes;
}

/// One side of a look, its light one or its dark one.
@immutable
final class LookSide {
  const LookSide({
    required this.tokens,
    this.shell,
    this.extensions = const [],
    this.fontFamily,
    this.fontFamilyFallback,
    this.scene,
    this.highContrast,
    this.strict = false,
  });

  final LookTokens tokens;

  /// The shell's grounds and sizes; null for [ShellLook.fromLook] of [tokens], whose selected row
  /// reads at 7:1 where the side is [strict].
  final ShellLook? shell;

  /// The app's own, beside caney's; one of a type caney adds takes caney's place.
  final List<ThemeExtension<dynamic>> extensions;

  final String? fontFamily;
  final List<String>? fontFamilyFallback;
  final LookScenePainter? scene;
  final LookContrast? highContrast;

  /// Its colours read at 7:1, as those of `contrast` do: a brand's accent and a terminal's colours are held to it.
  final bool strict;

  ShellLook get shellLook =>
      shell ?? (strict ? strictShell(tokens) : ShellLook.fromLook(tokens));

  LookSide copyWith({
    LookTokens? tokens,
    ShellLook? shell,
    List<ThemeExtension<dynamic>>? extensions,
    String? fontFamily,
    List<String>? fontFamilyFallback,
    LookScenePainter? scene,
    LookContrast? highContrast,
    bool? strict,
  }) => LookSide(
    tokens: tokens ?? this.tokens,
    shell: shell ?? this.shell,
    extensions: extensions ?? this.extensions,
    fontFamily: fontFamily ?? this.fontFamily,
    fontFamilyFallback: fontFamilyFallback ?? this.fontFamilyFallback,
    scene: scene ?? this.scene,
    highContrast: highContrast ?? this.highContrast,
    strict: strict ?? this.strict,
  );
}
