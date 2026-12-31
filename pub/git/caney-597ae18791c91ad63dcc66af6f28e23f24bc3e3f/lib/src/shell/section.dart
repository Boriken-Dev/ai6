import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import 'panels.dart' show ShellPanel;

/// A heading over a run of sections in the rail.
@immutable
class SectionGroup {
  const SectionGroup({required this.id, required this.label});

  final String id;

  /// The heading the labelled rail shows, and what a screen reader says at the icon rail's divider.
  final String label;

  @override
  bool operator ==(Object other) =>
      other is SectionGroup && other.id == id && other.label == label;

  @override
  int get hashCode => Object.hash(id, label);
}

/// One area of an app: what the rail shows for it, the view beside the rail's side pane and the
/// main view.
///
/// The builders run when the section is first shown.
class AppSection {
  const AppSection({
    required this.id,
    required this.label,
    this.tooltip,
    this.icon,
    this.symbol,
    this.group,
    this.atFoot = false,
    this.listed = true,
    this.badge,
    this.keep = true,
    this.selectableText = true,
    required this.main,
    this.side,
    this.sideMin = 160,
    this.sideMax = double.infinity,
    this.right,
    this.bottom,
  }) : assert(
         icon != null || symbol != null,
         'a section needs an icon or a symbol',
       ),
       assert(sideMin <= sideMax, 'sideMin is not above sideMax');

  /// What the app and the layout call the section by.
  final String id;

  /// The name a tooltip and a screen reader say, and the labelled rail shows.
  final String label;

  /// What the rail says when the pointer rests on the entry; null: [label], where only the icon is
  /// drawn.
  final String? tooltip;

  /// What the rail draws; [symbol] when both are given.
  final IconData? icon;

  /// A widget drawn in place of [icon], 20 to 22 logical pixels, in the rail's colour.
  final Widget? symbol;

  /// The heading the section sits under; a rail draws a heading where the group changes.
  final SectionGroup? group;

  /// Whether the rail puts the entry below the others, beside its foot slot.
  final bool atFoot;

  /// Whether the rail, the phone bar and its More sheet have an entry for the section. One without is
  /// reached by its [id] alone (an address, a button of the app's own); while it is shown no entry is
  /// selected.
  final bool listed;

  /// How many things in the section want a look; nothing is drawn for zero.
  final ValueListenable<int>? badge;

  /// Whether a `ShellFrame` keeps [main] and its state while another section is shown. False for
  /// one that must not stay in memory (a secret shown) or is cheap to build again: it is disposed
  /// when another is chosen.
  final bool keep;

  /// Whether the text of [main] and [side] can be selected and copied.
  final bool selectableText;

  /// What the section shows.
  final WidgetBuilder main;

  /// The section's list or tree beside [main]; none for a section with nothing to choose from.
  final WidgetBuilder? side;

  /// The least and the most the side pane's width may be.
  final double sideMin, sideMax;

  /// The section's own panels, shown in place of the frame's while the section is. Whether each slot
  /// is open, its size and its placement are the frame's, one for every section.
  final ShellPanel? right, bottom;
}
