import 'package:material_ui/material_ui.dart';

import 'breakpoints.dart';
import 'frame.dart';
import 'kept_alive.dart';
import 'layout.dart';
import 'shell_words.dart';
import 'tool_button.dart';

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
    this.leading,
    this.titleStyle,
    this.header,
    this.menu,
    this.shortcuts = const {},
    this.windowed = true,
    this.selectableText = true,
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

  /// A picture before the title, no higher than the bar. [title] alone is read to a screen reader.
  final Widget? leading;

  /// What is different in the title's text: its typeface, its weight.
  final TextStyle? titleStyle;

  /// Draws the panel's bar in place of [leading], its title and buttons, given the buttons ([LayoutControls]; in
  /// a window, the one that brings the panel back) to put in it: the app's own tabs, for one.
  /// [title] stays what a screen reader calls the panel.
  final Widget Function(BuildContext context, Widget controls)? header;

  /// The app's own entries of the panel's menu, before its window and its placements; read at each press.
  final ShellMenuItems? menu;

  /// The keys the app bound to what a button of the bar does, as in [LayoutControls.shortcuts].
  final Map<LayoutButton, String> shortcuts;

  /// Whether a right panel lies at the start side instead, between the rail and the section, taking
  /// room from it as it does at the end; a bottom panel ignores it. Its body keeps its state when
  /// this changes.
  final bool atStart;

  /// Whether a bottom panel lies under the main view alone, with the section's side pane at its full
  /// height beside both; a right panel ignores it.
  final bool underMain;

  /// Whether the text of [body] can be selected and copied.
  final bool selectableText;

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
  /// One menu of the app's entries, a window of its own and the placements.
  menu,

  /// Out to a window of its own.
  window,

  /// The menu of placements.
  place,

  /// Fill the work area, or give it back.
  fill,

  /// Close the panel.
  close,
}

/// The buttons of the panel in [slot]: a menu of the app's own [items], a window of its own (where the app has
/// windows) and the placements; fill the work area or give it back (beside the main view); and close. The frame
/// draws them in each panel's header; an app may draw them elsewhere in the frame too. Each is a [ToolButton].
class LayoutControls extends StatelessWidget {
  const LayoutControls({
    super.key,
    required this.slot,
    this.buttons = const {
      LayoutButton.menu,
      LayoutButton.fill,
      LayoutButton.close,
    },
    this.shortcuts = const {},
    this.items,
  });

  final PanelSlot slot;

  /// The buttons to draw, in their own order: the window and the placements have buttons of their own too.
  final Set<LayoutButton> buttons;

  /// The keys the app bound to what a button does ([ShortcutTable.keys]), shown in its tooltip or in the menu.
  final Map<LayoutButton, String> shortcuts;

  /// The first entries of the menu, read at each press.
  final ShellMenuItems? items;

  @override
  Widget build(BuildContext context) {
    final frame = ShellFrame.of(context);
    final words = ShellWords.of(context);
    final placement = frame.placement(slot);
    final mine = slot == PanelSlot.right ? PanelFocus.right : PanelFocus.bottom;
    final focused = frame.focus == mine;
    final windows =
        frame.canOpenWindow(slot) && placement != PanelPlacement.window;
    List<ShellMenuItem> places() => [
      for (final each in const [
        null,
        PanelPlacement.side,
        PanelPlacement.sheet,
        PanelPlacement.fullScreen,
      ])
        ShellMenuItem(
          label: words.panelPlacement(each),
          checked: frame.pinned(slot) == each,
          onPressed: () => frame.place(slot, each),
        ),
    ];
    List<ShellMenuItem> all(List<ShellMenuItem> app) => [
      ...app,
      if (app.isNotEmpty) const ShellMenuItem.divider(),
      if (windows) ...[
        ShellMenuItem(
          label: words.panelWindow,
          icon: Icons.open_in_new,
          keys: shortcuts[LayoutButton.window],
          onPressed: () => frame.openWindow(slot),
        ),
        const ShellMenuItem.divider(),
      ],
      ...places(),
    ];
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (buttons.contains(LayoutButton.menu))
          ToolMenu(
            icon: Icons.more_horiz,
            tooltip: words.panelMenu,
            keys: shortcuts[LayoutButton.menu],
            items: () => switch (items?.call()) {
              final Future<List<ShellMenuItem>> later => later.then(all),
              final List<ShellMenuItem>? now => all(now ?? const []),
            },
          ),
        if (buttons.contains(LayoutButton.window) && windows)
          ToolButton(
            icon: Icons.open_in_new,
            tooltip: words.panelWindow,
            keys: shortcuts[LayoutButton.window],
            onPressed: () => frame.openWindow(slot),
          ),
        if (buttons.contains(LayoutButton.place))
          ToolMenu(
            icon: Icons.view_quilt_outlined,
            tooltip: words.panelPlace,
            keys: shortcuts[LayoutButton.place],
            items: places,
          ),
        if (buttons.contains(LayoutButton.fill) &&
            (placement == PanelPlacement.side ||
                placement == PanelPlacement.sheet))
          ToolButton(
            icon: focused ? Icons.close_fullscreen : Icons.open_in_full,
            tooltip: focused ? words.panelRestore : words.panelFocus,
            keys: shortcuts[LayoutButton.fill],
            onPressed: () => frame.setFocus(focused ? PanelFocus.none : mine),
          ),
        if (buttons.contains(LayoutButton.close))
          ToolButton(
            icon: Icons.close,
            tooltip: words.panelClose,
            keys: shortcuts[LayoutButton.close],
            onPressed: () => frame.closePanel(slot),
          ),
      ],
    );
  }
}
