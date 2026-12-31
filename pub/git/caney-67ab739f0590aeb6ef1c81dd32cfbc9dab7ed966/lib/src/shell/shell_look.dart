import 'dart:ui' show lerpDouble;

import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'wash.dart';

/// The values of the shell's own parts, built from [LookTokens]: the rail and bar grounds, the
/// selected entry, and the sizes the shell is laid out in.
///
/// An app puts one in `ThemeData.extensions`, or leaves it out and [ShellLook.of] derives it from
/// the theme's [LookTokens].
@immutable
final class ShellLook extends ThemeExtension<ShellLook> {
  const ShellLook({
    required this.rail,
    required this.bar,
    required this.selected,
    required this.onSelected,
    this.iconRailWidth = 56,
    this.namedRailWidth = 88,
    this.railWidth = 226,
    this.barHeight = 56,
    this.selectedDecoration,
    this.selectedIcon,
    this.railPadding = const EdgeInsets.symmetric(horizontal: 6, vertical: 8),
    this.rowHeight,
    this.rowGap = 4,
    this.toolIconSize,
    this.sideTitle,
    this.sideSubtitle,
    this.sideTitleSelected,
    this.sideSubtitleSelected,
    this.briefPadding,
  });

  /// The shell's grounds from [look]: the rail and the bar on `surface`, the selected entry a wash
  /// of `accent` on it with `text` over it: 16 %, or thinner until `accent`, `text` and `muted`
  /// read on it at 4.5:1, under a pointer too.
  factory ShellLook.fromLook(LookTokens look) => ShellLook(
    rail: look.surface,
    bar: look.surface,
    selected: readingWash(look),
    onSelected: look.text,
  );

  /// The theme's own [ShellLook], else [ShellLook.fromLook] of [LookTokens.of].
  static ShellLook of(BuildContext context) =>
      Theme.of(context).extension<ShellLook>() ??
      ShellLook.fromLook(LookTokens.of(context));

  /// The ground of the rail and its side pane, and of the top bar.
  final Color rail, bar;

  /// The ground of the selected entry, and the colour of its icon and text.
  final Color selected, onSelected;

  /// The rail's width with icons alone, with names under them (wider as the person enlarges text), and
  /// with labels beside them.
  final double iconRailWidth, namedRailWidth, railWidth;

  /// The top bar's height.
  final double barHeight;

  /// What the rail draws behind its selected entry in place of the fill [selected]: a border, a
  /// gradient, a glow. The ink and the focus ring follow the corners of a [BoxDecoration], or of a
  /// [ShapeDecoration] with a [RoundedRectangleBorder]. [onSelected] must read over it.
  final Decoration? selectedDecoration;

  /// The colour of the selected entry's icon in the rail; null: [onSelected].
  final Color? selectedIcon;

  /// Around the rail's entries, inside what scrolls. The entries at the foot take the sides alone.
  final EdgeInsetsGeometry railPadding;

  /// The least height of a rail entry (text enlarged by the person makes it taller); null: 35 for a pointer and 44
  /// for a finger, by [LookTokens.density].
  final double? rowHeight;

  /// The room between two rail entries.
  final double rowGap;

  /// The size of the icons in the shell's tools: a `ToolButton`, a `CopyButton`, a `SearchField`. Null: 16 for a
  /// pointer and 18 for a finger, by [LookTokens.density]. A button too small for it grows.
  final double? toolIconSize;

  /// The text of a `SideRow`, over the theme's `bodyLarge` in [LookTokens.text] for its title and
  /// `bodySmall` in [LookTokens.muted] for its second line: what one gives wins, the rest stays.
  final TextStyle? sideTitle, sideSubtitle;

  /// The same while the row is selected, over [sideTitle] and [sideSubtitle] in [onSelected].
  final TextStyle? sideTitleSelected, sideSubtitleSelected;

  /// Around what a brief row of an `ItemTable` holds; null: 12 at the start and 6 above and below.
  final EdgeInsetsGeometry? briefPadding;

  @override
  ShellLook copyWith({
    Color? rail,
    Color? bar,
    Color? selected,
    Color? onSelected,
    double? iconRailWidth,
    double? namedRailWidth,
    double? railWidth,
    double? barHeight,
    Decoration? selectedDecoration,
    Color? selectedIcon,
    EdgeInsetsGeometry? railPadding,
    double? rowHeight,
    double? rowGap,
    double? toolIconSize,
    TextStyle? sideTitle,
    TextStyle? sideSubtitle,
    TextStyle? sideTitleSelected,
    TextStyle? sideSubtitleSelected,
    EdgeInsetsGeometry? briefPadding,
  }) => ShellLook(
    rail: rail ?? this.rail,
    bar: bar ?? this.bar,
    selected: selected ?? this.selected,
    onSelected: onSelected ?? this.onSelected,
    iconRailWidth: iconRailWidth ?? this.iconRailWidth,
    namedRailWidth: namedRailWidth ?? this.namedRailWidth,
    railWidth: railWidth ?? this.railWidth,
    barHeight: barHeight ?? this.barHeight,
    selectedDecoration: selectedDecoration ?? this.selectedDecoration,
    selectedIcon: selectedIcon ?? this.selectedIcon,
    railPadding: railPadding ?? this.railPadding,
    rowHeight: rowHeight ?? this.rowHeight,
    rowGap: rowGap ?? this.rowGap,
    toolIconSize: toolIconSize ?? this.toolIconSize,
    sideTitle: sideTitle ?? this.sideTitle,
    sideSubtitle: sideSubtitle ?? this.sideSubtitle,
    sideTitleSelected: sideTitleSelected ?? this.sideTitleSelected,
    sideSubtitleSelected: sideSubtitleSelected ?? this.sideSubtitleSelected,
    briefPadding: briefPadding ?? this.briefPadding,
  );

  @override
  ShellLook lerp(ShellLook? other, double t) {
    if (other == null) return this;
    return ShellLook(
      rail: Color.lerp(rail, other.rail, t)!,
      bar: Color.lerp(bar, other.bar, t)!,
      selected: Color.lerp(selected, other.selected, t)!,
      onSelected: Color.lerp(onSelected, other.onSelected, t)!,
      iconRailWidth: lerpDouble(iconRailWidth, other.iconRailWidth, t)!,
      namedRailWidth: lerpDouble(namedRailWidth, other.namedRailWidth, t)!,
      railWidth: lerpDouble(railWidth, other.railWidth, t)!,
      barHeight: lerpDouble(barHeight, other.barHeight, t)!,
      selectedDecoration: Decoration.lerp(
        selectedDecoration,
        other.selectedDecoration,
        t,
      ),
      selectedIcon: selectedIcon == null && other.selectedIcon == null
          ? null
          : Color.lerp(
              selectedIcon ?? onSelected,
              other.selectedIcon ?? other.onSelected,
              t,
            ),
      railPadding: EdgeInsetsGeometry.lerp(railPadding, other.railPadding, t)!,
      // One that follows the density is not a number to go to or from.
      rowHeight: rowHeight == null || other.rowHeight == null
          ? (t < .5 ? rowHeight : other.rowHeight)
          : lerpDouble(rowHeight, other.rowHeight, t),
      rowGap: lerpDouble(rowGap, other.rowGap, t)!,
      toolIconSize: toolIconSize == null || other.toolIconSize == null
          ? (t < .5 ? toolIconSize : other.toolIconSize)
          : lerpDouble(toolIconSize, other.toolIconSize, t),
      sideTitle: TextStyle.lerp(sideTitle, other.sideTitle, t),
      sideSubtitle: TextStyle.lerp(sideSubtitle, other.sideSubtitle, t),
      sideTitleSelected: TextStyle.lerp(
        sideTitleSelected,
        other.sideTitleSelected,
        t,
      ),
      sideSubtitleSelected: TextStyle.lerp(
        sideSubtitleSelected,
        other.sideSubtitleSelected,
        t,
      ),
      briefPadding: briefPadding == null || other.briefPadding == null
          ? (t < .5 ? briefPadding : other.briefPadding)
          : EdgeInsetsGeometry.lerp(briefPadding, other.briefPadding, t),
    );
  }

  @override
  bool operator ==(Object other) =>
      other is ShellLook &&
      other.rail == rail &&
      other.bar == bar &&
      other.selected == selected &&
      other.onSelected == onSelected &&
      other.iconRailWidth == iconRailWidth &&
      other.namedRailWidth == namedRailWidth &&
      other.railWidth == railWidth &&
      other.barHeight == barHeight &&
      other.selectedDecoration == selectedDecoration &&
      other.selectedIcon == selectedIcon &&
      other.railPadding == railPadding &&
      other.rowHeight == rowHeight &&
      other.rowGap == rowGap &&
      other.toolIconSize == toolIconSize &&
      other.sideTitle == sideTitle &&
      other.sideSubtitle == sideSubtitle &&
      other.sideTitleSelected == sideTitleSelected &&
      other.sideSubtitleSelected == sideSubtitleSelected &&
      other.briefPadding == briefPadding;

  @override
  int get hashCode => Object.hash(
    rail,
    bar,
    selected,
    onSelected,
    iconRailWidth,
    namedRailWidth,
    railWidth,
    barHeight,
    selectedDecoration,
    selectedIcon,
    railPadding,
    rowHeight,
    rowGap,
    toolIconSize,
    sideTitle,
    sideSubtitle,
    sideTitleSelected,
    sideSubtitleSelected,
    briefPadding,
  );
}
