import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'breakpoints.dart';
import 'frame.dart';
import 'kept_alive.dart';
import 'layout.dart';
import 'shell_words.dart';

/// Which part of the frame takes the whole work area, the rest kept as it was; never remembered.
enum PanelFocus {
  /// Every part where the layout puts it.
  none,

  /// The section's main view alone.
  main,

  /// The right panel alone.
  right,

  /// The bottom panel alone.
  bottom,
}

/// A panel of a [ShellFrame], at the right or the bottom: its title, its body and its sizes.
///
/// The frame places it as [ShellLayout.panelPlacement] says, or by the window's width: beside the
/// main view, a sheet over it or full screen, as [ShellBreakpoints.placementFor] says. The body keeps
/// its state between those and a window of its own, and while the panel is closed unless [keep] is
/// false.
@immutable
class ShellPanel {
  const ShellPanel({
    required this.title,
    required this.body,
    this.size = 360,
    this.minSize = 200,
    this.maxSize = double.infinity,
    this.maxShare = 1,
    this.keep = true,
    this.atStart = false,
    this.underMain = false,
    this.header,
    this.windowed = true,
    this.windowTitle,
    this.windowSize = const Size(480, 640),
  }) : assert(maxShare > 0 && maxShare <= 1, 'maxShare is a part of the frame');

  /// The heading over the body, and what a screen reader calls the panel.
  final String title;

  /// What the panel shows.
  final WidgetBuilder body;

  /// The width of a right panel, or the height of a bottom one, before the person changes it; and
  /// the least and most it may be.
  final double size, minSize, maxSize;

  /// The most of the frame's width (or height, for a bottom panel) it may take beside the main view.
  final double maxShare;

  /// Whether the body stays built, with its state, while the panel is closed or another section is
  /// shown. It is built when first shown; [KeptAlive.shownOf] tells it whether it is in front.
  final bool keep;

  /// Draws the panel's bar in place of its title and buttons, given the buttons ([LayoutControls]; in
  /// a window, the one that brings the panel back) to put in it: the app's own tabs, for one.
  /// [title] stays what a screen reader calls the panel.
  final Widget Function(BuildContext context, Widget controls)? header;

  /// Whether a right panel lies at the start side instead, between the rail and the section, taking
  /// room from it as it does at the end; a bottom panel ignores it. Its body keeps its state when
  /// this changes.
  final bool atStart;

  /// Whether a bottom panel lies under the main view alone, with the section's side pane at its full
  /// height beside both; a right panel ignores it.
  final bool underMain;

  /// Whether the panel may go out to a window of its own where the app has windows; false leaves the
  /// button out.
  final bool windowed;

  /// The title of the window the panel goes out to; [title] when null.
  final String? windowTitle;

  /// The size of that window.
  final Size windowSize;
}

/// One of the [LayoutControls].
enum LayoutButton {
  /// Out to a window of its own.
  window,

  /// The menu of placements.
  place,

  /// Fill the work area, or give it back.
  fill,

  /// Close the panel.
  close,
}

/// The buttons that place, focus and close the panel in [slot]: out to a window (where the app
/// has windows), a menu of placements, fill the work area or give it back (beside the main view),
/// and close. The frame draws them in each panel's header; an app may draw them elsewhere in the
/// frame too, with [buttons] alone where there is no room for all (40 logical pixels each).
class LayoutControls extends StatelessWidget {
  const LayoutControls({
    super.key,
    required this.slot,
    this.buttons = const {...LayoutButton.values},
    this.shortcuts = const {},
  });

  final PanelSlot slot;

  /// The buttons to draw, in their own order.
  final Set<LayoutButton> buttons;

  /// The keys the app bound to what a button does ([ShortcutTable.keys]), shown in its tooltip.
  final Map<LayoutButton, String> shortcuts;

  @override
  Widget build(BuildContext context) {
    final frame = ShellFrame.of(context);
    final words = ShellWords.of(context);
    final tokens = LookTokens.of(context);
    final placement = frame.placement(slot);
    final pinned = frame.pinned(slot);
    final mine = slot == PanelSlot.right ? PanelFocus.right : PanelFocus.bottom;
    final focused = frame.focus == mine;
    Widget button(
      LayoutButton which,
      String tip,
      IconData icon,
      VoidCallback onPressed,
    ) => IconButton(
      tooltip: switch (shortcuts[which]) {
        final keys? => words.withKeys(tip, keys),
        null => tip,
      },
      visualDensity: VisualDensity.compact,
      color: tokens.muted,
      icon: Icon(icon, size: 18),
      onPressed: onPressed,
    );
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (buttons.contains(LayoutButton.window) &&
            frame.canOpenWindow(slot) &&
            placement != PanelPlacement.window)
          // A browser opens a window only inside the click: this calls AppWindows.open in it.
          button(
            LayoutButton.window,
            words.panelWindow,
            Icons.open_in_new,
            () => frame.openWindow(slot),
          ),
        if (buttons.contains(LayoutButton.place))
          MenuAnchor(
            menuChildren: [
              for (final each in const [
                null,
                PanelPlacement.side,
                PanelPlacement.sheet,
                PanelPlacement.fullScreen,
              ])
                MenuItemButton(
                  leadingIcon: Icon(
                    pinned == each ? Icons.check : null,
                    size: 18,
                  ),
                  onPressed: () => frame.place(slot, each),
                  child: Text(words.panelPlacement(each)),
                ),
            ],
            builder: (context, menu, _) => button(
              LayoutButton.place,
              words.panelPlace,
              Icons.view_quilt_outlined,
              () => menu.isOpen ? menu.close() : menu.open(),
            ),
          ),
        if (buttons.contains(LayoutButton.fill) &&
            (placement == PanelPlacement.side ||
                placement == PanelPlacement.sheet))
          focused
              ? button(
                  LayoutButton.fill,
                  words.panelRestore,
                  Icons.close_fullscreen,
                  () => frame.setFocus(PanelFocus.none),
                )
              : button(
                  LayoutButton.fill,
                  words.panelFocus,
                  Icons.open_in_full,
                  () => frame.setFocus(mine),
                ),
        if (buttons.contains(LayoutButton.close))
          button(
            LayoutButton.close,
            words.panelClose,
            Icons.close,
            () => frame.closePanel(slot),
          ),
      ],
    );
  }
}
