import 'package:material_ui/material_ui.dart';

import '../look/look_tokens.dart';
import '../terminal/terminal_look.dart';
import 'app_look.dart';
import 'look_side.dart';

/// The looks caney brings. An app offers the ones it puts in its list, in its order.
abstract final class BasicLooks {
  /// Plain greys, small corners: what an app starts with.
  static final neutral = AppLook(
    id: 'neutral',
    label: 'Neutral',
    light: const LookSide(
      tokens: LookTokens(
        bg: Color(0xFFFFFFFF),
        surface: Color(0xFFF4F4F5),
        raised: Color(0xFFFFFFFF),
        border: Color(0xFFD4D4D8),
        text: Color(0xFF18181B),
        muted: Color(0xFF4F4F57),
        accent: Color(0xFF2353BE),
        onAccent: Color(0xFFFFFFFF),
        success: Color(0xFF1B6B2F),
        warning: Color(0xFF804900),
        danger: Color(0xFFB3261E),
        focus: Color(0xFFA34700),
        radius: 6,
        controlRadius: 4,
        plate: Color(0xFF757575),
      ),
    ),
    dark: const LookSide(
      tokens: LookTokens(
        bg: Color(0xFF121214),
        surface: Color(0xFF1B1B1E),
        raised: Color(0xFF26262A),
        border: Color(0xFF3A3A40),
        text: Color(0xFFEDEDF0),
        muted: Color(0xFFB4B4BC),
        accent: Color(0xFF8AB0FF),
        onAccent: Color(0xFF0A1633),
        success: Color(0xFF7FD68F),
        warning: Color(0xFFF2B866),
        danger: Color(0xFFFF9A90),
        focus: Color(0xFFFFB454),
        radius: 6,
        controlRadius: 4,
      ),
    ),
  );

  /// Warm, like paper.
  static final paper = AppLook(
    id: 'paper',
    label: 'Paper',
    light: const LookSide(
      tokens: LookTokens(
        bg: Color(0xFFFBF7EF),
        surface: Color(0xFFF3ECDD),
        raised: Color(0xFFFFFCF5),
        border: Color(0xFFD9CEB8),
        text: Color(0xFF2C241A),
        muted: Color(0xFF574B3C),
        accent: Color(0xFF834711),
        onAccent: Color(0xFFFFFFFF),
        success: Color(0xFF2C6427),
        warning: Color(0xFF735000),
        danger: Color(0xFFA8291F),
        focus: Color(0xFF1C58A0),
        plate: Color(0xFF777470),
      ),
    ),
    dark: const LookSide(
      tokens: LookTokens(
        bg: Color(0xFF1E1A15),
        surface: Color(0xFF27211A),
        raised: Color(0xFF322A21),
        border: Color(0xFF4A4033),
        text: Color(0xFFF0E8DA),
        muted: Color(0xFFC4B8A3),
        accent: Color(0xFFE3A468),
        onAccent: Color(0xFF2A1804),
        success: Color(0xFF95CE85),
        warning: Color(0xFFE8BC5A),
        danger: Color(0xFFF7A99C),
        focus: Color(0xFF8CBCFF),
      ),
    ),
  );

  /// Cool greys, like slate.
  static final slate = AppLook(
    id: 'slate',
    label: 'Slate',
    light: const LookSide(
      tokens: LookTokens(
        bg: Color(0xFFF7F9FB),
        surface: Color(0xFFEBEFF4),
        raised: Color(0xFFFFFFFF),
        border: Color(0xFFCBD3DE),
        text: Color(0xFF16202C),
        muted: Color(0xFF435062),
        accent: Color(0xFF0B5F6B),
        onAccent: Color(0xFFFFFFFF),
        success: Color(0xFF1B6440),
        warning: Color(0xFF7A4C00),
        danger: Color(0xFFA8222E),
        focus: Color(0xFF7A3DB8),
        radius: 8,
        controlRadius: 6,
        plate: Color(0xFF70767E),
      ),
    ),
    dark: const LookSide(
      tokens: LookTokens(
        bg: Color(0xFF10151C),
        surface: Color(0xFF18202A),
        raised: Color(0xFF222C38),
        border: Color(0xFF364354),
        text: Color(0xFFE6ECF3),
        muted: Color(0xFFADBBCB),
        accent: Color(0xFF5CC8D8),
        onAccent: Color(0xFF04222A),
        success: Color(0xFF7DD6A4),
        warning: Color(0xFFEDBE68),
        danger: Color(0xFFFFA3AB),
        focus: Color(0xFFD6A6FF),
        radius: 8,
        controlRadius: 6,
      ),
    ),
  );

  /// A terminal: monospace, compact, square. A brand does not change it.
  static final terminal = AppLook(
    id: 'terminal',
    label: 'Terminal',
    brandable: false,
    light: const LookSide(
      fontFamily: 'monospace',
      fontFamilyFallback: TerminalLook.systemFonts,
      tokens: LookTokens(
        bg: Color(0xFFF7F9F4),
        surface: Color(0xFFECEFE8),
        raised: Color(0xFFFFFFFF),
        border: Color(0xFFBFC8B8),
        text: Color(0xFF14201A),
        muted: Color(0xFF445346),
        accent: Color(0xFF1A5F24),
        onAccent: Color(0xFFFFFFFF),
        success: Color(0xFF1A5F24),
        warning: Color(0xFF6E5000),
        danger: Color(0xFFA0231B),
        focus: Color(0xFF1C4FA0),
        radius: 0,
        controlRadius: 0,
        gap: 8,
        padding: 6,
        density: VisualDensity.compact,
        plate: Color(0xFF70786C),
      ),
    ),
    dark: const LookSide(
      fontFamily: 'monospace',
      fontFamilyFallback: TerminalLook.systemFonts,
      tokens: LookTokens(
        bg: Color(0xFF0A0C0A),
        surface: Color(0xFF101310),
        raised: Color(0xFF171B17),
        border: Color(0xFF343D34),
        text: Color(0xFFD6E6D6),
        muted: Color(0xFF9DB29D),
        accent: Color(0xFF7FD67F),
        onAccent: Color(0xFF04140A),
        success: Color(0xFF7FD67F),
        warning: Color(0xFFE0C060),
        danger: Color(0xFFF5928A),
        focus: Color(0xFFE8C34A),
        radius: 0,
        controlRadius: 0,
        gap: 8,
        padding: 6,
        density: VisualDensity.compact,
      ),
    ),
  );

  /// Black, white and strong colours, everything at 7:1: what every look becomes while the system asks for high
  /// contrast, at its own sizes. A brand does not change it.
  static final contrast = AppLook(
    id: 'contrast',
    label: 'High contrast',
    brandable: false,
    light: const LookSide(
      strict: true,
      tokens: LookTokens(
        bg: Color(0xFFFFFFFF),
        surface: Color(0xFFFFFFFF),
        raised: Color(0xFFFFFFFF),
        border: Color(0xFF000000),
        text: Color(0xFF000000),
        muted: Color(0xFF1F1F1F),
        accent: Color(0xFF00267A),
        onAccent: Color(0xFFFFFFFF),
        success: Color(0xFF0A4212),
        warning: Color(0xFF4F2D00),
        danger: Color(0xFF7D000E),
        focus: Color(0xFFA3006B),
        scrim: Color(0xD9000000),
        radius: 4,
        controlRadius: 4,
        plate: Color(0xFF757575),
      ),
    ),
    dark: const LookSide(
      strict: true,
      tokens: LookTokens(
        bg: Color(0xFF000000),
        surface: Color(0xFF1C1C1C),
        raised: Color(0xFF282828),
        border: Color(0xFFFFFFFF),
        text: Color(0xFFFFFFFF),
        muted: Color(0xFFE6E6E6),
        accent: Color(0xFFFFE14D),
        onAccent: Color(0xFF000000),
        success: Color(0xFF7CFF8E),
        warning: Color(0xFFFFB84D),
        danger: Color(0xFFFFA8A8),
        focus: Color(0xFF4DD8FF),
        scrim: Color(0xD9000000),
        radius: 4,
        controlRadius: 4,
      ),
    ),
  );

  /// All five, for a gallery or a test.
  static final List<AppLook> all = List.unmodifiable([
    neutral,
    paper,
    slate,
    terminal,
    contrast,
  ]);
}
