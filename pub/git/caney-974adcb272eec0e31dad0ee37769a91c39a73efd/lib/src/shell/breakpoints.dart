import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'layout.dart' show PanelPlacement;

/// How a window of a given width lays the shell out.
enum ShellForm {
  /// A bar of a few entries at the bottom, the rest behind "more".
  phone,

  /// One view at a time, the rail and the side pane in a drawer.
  drawer,

  /// The rail with icons alone, beside the views.
  iconRail,

  /// The rail with a label beside each icon, beside the views.
  labelledRail,
}

/// The window widths, in logical pixels, at which the shell changes form: below [phone] the phone
/// bar, below [compact] the drawer, below [wide] the icon rail, from [wide] the labelled rail.
///
/// Neighbouring numbers may be equal, and the step between them is then never answered: `phone`
/// and `compact` equal give no drawer, `compact` and `wide` equal give no icon rail, and a
/// `phone` of 0 gives no phone bar; a `wide` of [double.infinity] keeps the icons alone at every
/// width. Numbers that decrease are an assertion.
///
/// A panel nobody pinned lies beside the main view from [panelBeside] ([wide] when null), is a sheet
/// from [panelSheet] ([compact] when null) and fills the window below.
@immutable
class ShellBreakpoints {
  const ShellBreakpoints({
    this.phone = 600,
    this.compact = 900,
    this.wide = 1200,
    this.panelBeside,
    this.panelSheet,
  }) : assert(phone >= 0, 'a breakpoint is not negative'),
       assert(
         phone <= compact && compact <= wide,
         'phone, compact and wide must not decrease',
       );

  final double phone, compact, wide;
  final double? panelBeside, panelSheet;

  /// The form of a window [width] logical pixels wide.
  ShellForm formFor(double width) {
    if (width < phone) return ShellForm.phone;
    if (width < compact) return ShellForm.drawer;
    if (width < wide) return ShellForm.iconRail;
    return ShellForm.labelledRail;
  }

  /// How a frame [width] wide places a panel nobody pinned.
  PanelPlacement placementFor(double width) {
    final beside = panelBeside ?? wide;
    if (width >= beside) return PanelPlacement.side;
    if (width >= math.min(panelSheet ?? compact, beside)) {
      return PanelPlacement.sheet;
    }
    return PanelPlacement.fullScreen;
  }

  /// The form of the window [context] is drawn in.
  ShellForm of(BuildContext context) =>
      formFor(MediaQuery.sizeOf(context).width);

  @override
  bool operator ==(Object other) =>
      other is ShellBreakpoints &&
      other.phone == phone &&
      other.compact == compact &&
      other.wide == wide &&
      other.panelBeside == panelBeside &&
      other.panelSheet == panelSheet;

  @override
  int get hashCode =>
      Object.hash(phone, compact, wide, panelBeside, panelSheet);
}
