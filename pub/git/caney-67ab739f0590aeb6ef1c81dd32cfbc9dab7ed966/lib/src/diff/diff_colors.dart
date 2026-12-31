// What a difference is drawn in: a wash of the look's success and danger behind a line, a stronger one behind a changed word,
// and each foreground moved as far as it takes to read on the ground it is on.
import 'package:material_ui/material_ui.dart';

import '../appearance/colors.dart';
import '../code/colours.dart' show codeStyle;
import '../code/syntax.dart' show CodeKind;
import '../look/contrast.dart';
import '../look/look_tokens.dart';

final class DiffColors {
  DiffColors(this.look)
    // A look made for strong contrast keeps it in a difference.
    : need = contrastRatio(look.muted, look.surface) >= 7 ? 7 : 4.5,
      added = _wash(look.success, look.surface, .14),
      removed = _wash(look.danger, look.surface, .14),
      addedMark = _wash(look.success, look.surface, .30),
      removedMark = _wash(look.danger, look.surface, .30);

  final LookTokens look;
  final double need;
  final Color added, removed, addedMark, removedMark;

  Color text(Color ground) => _on(look.text, ground);
  Color muted(Color ground) => _on(look.muted, ground);
  Color success(Color ground) => _on(look.success, ground);
  Color danger(Color ground) => _on(look.danger, ground);

  TextStyle code(CodeKind kind, Color ground) {
    final own = codeStyle(kind, look);
    return own.copyWith(color: _on(own.color ?? look.text, ground));
  }

  final _read = <(Color, Color), Color>{};

  Color _on(Color color, Color ground) => _read[(color, ground)] ??=
      readable(color, (_) => [ground], minimum: need) ?? readingOn(ground);

  static Color _wash(Color hue, Color on, double alpha) =>
      Color(Color.alphaBlend(hue.withValues(alpha: alpha), on).toARGB32());
}
