import 'package:material_ui/material_ui.dart';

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
  Widget build(BuildContext context) => Semantics(
    container: true,
    label: label,
    child: SegmentedButton<T>(
      showSelectedIcon: false,
      style: compact
          ? const ButtonStyle(
              visualDensity: VisualDensity.compact,
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
            )
          : null,
      segments: segments,
      selected: {selected},
      onSelectionChanged: (chosen) => onChanged(chosen.first),
    ),
  );
}
