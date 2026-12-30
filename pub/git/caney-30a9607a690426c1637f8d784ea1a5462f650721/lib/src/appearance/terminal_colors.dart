import 'package:material_ui/material_ui.dart';

import '../look/look_tokens.dart';
import '../terminal/terminal_look.dart';
import 'colors.dart';

/// A terminal's colours on a side of a look: its ground, text and accent, and the sixteen that programs ask for moved
/// until they read on that ground at [minimum].
TerminalLook terminalColors(
  LookTokens look,
  Brightness brightness, {
  double minimum = 4.5,
}) {
  final dark = brightness == Brightness.dark;
  final usual = dark ? TerminalLook.dark : TerminalLook.light;
  return usual.copyWith(
    background: look.bg,
    // A program lays its default text on the colours too: on a light ground only black reads on all of them.
    foreground: dark ? look.text : const Color(0xFF000000),
    cursor: look.accent,
    selection: Color.alphaBlend(look.accent.withValues(alpha: .3), look.bg),
    colors: [
      for (final (at, colour) in usual.colors.indexed)
        // Black on a dark ground is what programs lay under text.
        dark && at == 0
            ? colour
            : readable(colour, (_) => [look.bg], minimum: minimum) ??
                  readingOn(look.bg),
    ],
  );
}
