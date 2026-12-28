import 'package:caney_core/caney_core.dart' show GlyphSymbol, WordSymbol;
import 'package:material_ui/material_ui.dart';

import 'words.dart';

/// A symbol that is an icon.
final class IconSymbol extends WordSymbol {
  const IconSymbol(this.icon);

  final IconData icon;

  @override
  bool operator ==(Object other) => other is IconSymbol && other.icon == icon;

  @override
  int get hashCode => icon.hashCode;
}

/// A symbol a look paints in [color], within [size].
final class PaintedSymbol extends WordSymbol {
  const PaintedSymbol(this.paint);

  final void Function(Canvas canvas, Size size, Color color) paint;

  @override
  bool operator ==(Object other) =>
      other is PaintedSymbol && other.paint == paint;

  @override
  int get hashCode => paint.hashCode;
}

/// The symbol the packs in scope draw for [name]; [icon] where none does; and without one nothing at all, which takes
/// no room.
class AppSymbol extends StatelessWidget {
  const AppSymbol(
    this.name, {
    super.key,
    this.icon,
    this.size,
    this.color,
    this.semanticsLabel,
  });

  /// The app's name for it.
  final String name;

  final IconData? icon;

  /// Null: the `IconTheme`'s, as of [color].
  final double? size;
  final Color? color;

  /// What a screen reader says; null, and it says nothing.
  final String? semanticsLabel;

  @override
  Widget build(BuildContext context) {
    final symbol = AppWords.of(context).symbol(name);
    final theme = IconTheme.of(context);
    final side = size ?? theme.size ?? 24;
    final colour =
        color ?? theme.color ?? DefaultTextStyle.of(context).style.color;
    final Widget drawn;
    switch (symbol) {
      case IconSymbol(:final icon):
        drawn = Icon(icon, size: side, color: color);
      case GlyphSymbol(:final text):
        // A picture that happens to be letters: no text to select or copy.
        drawn = SelectionContainer.disabled(
          child: SizedBox.square(
            dimension: side,
            child: FittedBox(
              fit: BoxFit.scaleDown,
              child: Text(
                text,
                textScaler: TextScaler.noScaling,
                style: TextStyle(
                  fontSize: side * 0.85,
                  height: 1,
                  color: colour,
                ),
              ),
            ),
          ),
        );
      case PaintedSymbol(:final paint):
        drawn = CustomPaint(
          size: Size.square(side),
          painter: _Painted(paint, colour ?? const Color(0xFF000000)),
        );
      default:
        final icon = this.icon;
        if (icon == null) return const SizedBox.shrink();
        drawn = Icon(icon, size: side, color: color);
    }
    final label = semanticsLabel;
    if (label == null) return ExcludeSemantics(child: drawn);
    return Semantics(
      label: label,
      child: ExcludeSemantics(child: drawn),
    );
  }
}

class _Painted extends CustomPainter {
  const _Painted(this.draw, this.color);

  final void Function(Canvas canvas, Size size, Color color) draw;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) => draw(canvas, size, color);

  @override
  bool shouldRepaint(_Painted old) => old.draw != draw || old.color != color;
}
