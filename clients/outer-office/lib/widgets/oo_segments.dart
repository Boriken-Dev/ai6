import 'package:material_ui/material_ui.dart';

import '../theme/oo_tokens.dart';

/// One choice out of a few that all stay in view: the segmented control, the chosen segment drawn
/// as chosen and the others as choices. It is reached by the keyboard (Tab to it, arrows between
/// segments, Space to choose) and named for a screen reader by [label], which says what is being
/// chosen ("Show", "Format"). Two text buttons, one disabled for being the chosen one, read the
/// wrong way round, and are not this.
class OoSegments<T> extends StatelessWidget {
  const OoSegments({
    required this.label,
    required this.segments,
    required this.selected,
    required this.onChanged,
    this.compact = true,
    super.key,
  });

  /// What is being chosen, for a screen reader.
  final String label;
  final List<ButtonSegment<T>> segments;
  final T selected;
  final ValueChanged<T> onChanged;

  /// Whether the control is drawn small, as it is beside a table's tools.
  final bool compact;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    return Semantics(
      container: true,
      label: label,
      child: SegmentedButton<T>(
        showSelectedIcon: false,
        style: ButtonStyle(
          visualDensity: compact ? VisualDensity.compact : null,
          tapTargetSize: compact ? MaterialTapTargetSize.shrinkWrap : null,
          // The chosen segment is the accent's tint with bold text, not only a paler fill.
          backgroundColor: WidgetStateProperty.resolveWith(
            (states) => states.contains(WidgetState.selected)
                ? tokens.accent.withValues(alpha: 0.28)
                : null,
          ),
          textStyle: WidgetStateProperty.resolveWith(
            (states) => TextStyle(
              fontWeight: states.contains(WidgetState.selected)
                  ? FontWeight.w700
                  : FontWeight.w400,
            ),
          ),
        ),
        segments: segments,
        selected: {selected},
        onSelectionChanged: (chosen) => onChanged(chosen.first),
      ),
    );
  }
}
