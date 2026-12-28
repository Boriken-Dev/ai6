// How the frame draws a panel: beside the main view, as a sheet, over the whole frame or in a window
// of its own. Private to the package.
import 'dart:math' as math;

import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'layout.dart';
import 'moved.dart';
import 'notices.dart';
import 'panels.dart';
import 'selectable_text_area.dart';
import 'shell_words.dart';
import 'tab_strip.dart';
import 'tool_button.dart';

/// The body of [panel], whose text can be selected where the panel says so.
Widget panelBody(ShellPanel panel) => PartText(
  selectable: panel.selectableText,
  child: Builder(builder: panel.body),
);

/// A panel as the frame draws it: its title and [controls] over its body, which [bodyKey] keeps
/// between placements.
class PanelView extends StatelessWidget {
  const PanelView({
    super.key,
    required this.panel,
    required this.bodyKey,
    required this.controls,
  });

  final ShellPanel panel;
  final GlobalKey bodyKey;
  final Widget controls;

  @override
  Widget build(BuildContext context) {
    final tokens = LookTokens.of(context);
    return Semantics(
      container: true,
      explicitChildNodes: true,
      label: panel.title,
      child: Material(
        color: tokens.surface,
        child: SafeArea(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              PanelBar(panel: panel, controls: controls),
              Divider(height: 1, color: tokens.border),
              Expanded(
                child: KeyedSubtree(
                  key: bodyKey,
                  child: Moved(child: panelBody(panel)),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// The app's own bar of [panel], or its title with [controls].
class PanelBar extends StatelessWidget {
  const PanelBar({super.key, required this.panel, required this.controls});

  final ShellPanel panel;
  final Widget controls;

  @override
  Widget build(BuildContext context) =>
      panel.header?.call(context, controls) ??
      PanelHeader(
        title: panel.title,
        titleStyle: panel.titleStyle,
        leading: panel.leading,
        trailing: controls,
      );
}

/// A panel's title, a semantics header, with [trailing] controls at its end.
class PanelHeader extends StatelessWidget {
  const PanelHeader({
    super.key,
    required this.title,
    this.titleStyle,
    this.leading,
    required this.trailing,
  });

  final String title;
  final TextStyle? titleStyle;
  final Widget? leading;
  final Widget trailing;

  @override
  Widget build(BuildContext context) => ConstrainedBox(
    constraints: BoxConstraints(minHeight: TabStrip.heightOf(context)),
    child: Padding(
      padding: const EdgeInsetsDirectional.fromSTEB(12, 0, 4, 0),
      child: Row(
        children: [
          if (leading case final leading?)
            Padding(
              padding: const EdgeInsetsDirectional.only(end: 8),
              child: ConstrainedBox(
                constraints: BoxConstraints(
                  maxHeight: TabStrip.heightOf(context) - 8,
                ),
                child: ExcludeSemantics(child: leading),
              ),
            ),
          Expanded(
            child: Semantics(
              header: true,
              child: Text(
                title,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: Theme.of(context).textTheme.titleSmall
                    ?.copyWith(color: LookTokens.of(context).text)
                    .merge(titleStyle),
              ),
            ),
          ),
          trailing,
        ],
      ),
    ),
  );
}

/// The width of a right panel's sheet, or the height of a bottom one's, asked to be [size] in a frame
/// [room] wide or high: some of the scrim is always left to close it by.
double sheetSize(PanelSlot slot, double size, double room) => size.clamp(
  0,
  slot == PanelSlot.right ? math.max(0, room - 48) : room * .85,
);

/// A panel over the frame at its end (its start when [atStart]) or its bottom, [size] wide or high, over a scrim that closes
/// it. Escape closes it too.
class PanelSheet extends StatelessWidget {
  const PanelSheet({
    super.key,
    required this.slot,
    this.atStart = false,
    required this.size,
    required this.onClose,
    required this.child,
  });

  final PanelSlot slot;
  final bool atStart;
  final double size;
  final VoidCallback onClose;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    return LayoutBuilder(
      builder: (context, box) {
        final panel = BlockSemantics(
          child: Material(
            elevation: 8,
            child: _Closing(onClose: onClose, child: child),
          ),
        );
        return Stack(
          children: [
            ModalBarrier(
              color: Colors.black54,
              dismissible: true,
              onDismiss: onClose,
              semanticsLabel: words.panelClose,
            ),
            if (slot == PanelSlot.right)
              PositionedDirectional(
                start: atStart ? 0 : null,
                end: atStart ? null : 0,
                top: 0,
                bottom: 0,
                width: sheetSize(slot, size, box.maxWidth),
                child: panel,
              )
            else
              Positioned(
                left: 0,
                right: 0,
                bottom: 0,
                height: sheetSize(slot, size, box.maxHeight),
                child: panel,
              ),
          ],
        );
      },
    );
  }
}

/// A panel over the whole frame. Escape closes it.
class PanelFullScreen extends StatelessWidget {
  const PanelFullScreen({
    super.key,
    required this.onClose,
    required this.child,
  });

  final VoidCallback onClose;
  final Widget child;

  @override
  Widget build(BuildContext context) => BlockSemantics(
    child: _Closing(onClose: onClose, child: child),
  );
}

/// [child] in a focus scope of its own that takes the focus, closed by Escape.
class _Closing extends StatelessWidget {
  const _Closing({required this.onClose, required this.child});

  final VoidCallback onClose;
  final Widget child;

  @override
  Widget build(BuildContext context) => CallbackShortcuts(
    bindings: {const SingleActivator(LogicalKeyboardKey.escape): onClose},
    child: FocusScope(autofocus: true, child: child),
  );
}

/// A panel in a window of its own: the app's theme, words and direction, its own notices, and a
/// button that brings it back. Its body comes with its state, by [bodyKey].
///
/// [app] is the frame's context, null once the frame is out of the tree; [panel] is null once it is gone; [changes] tells when the frame was
/// built again (a new panel, theme or direction).
class PanelWindow extends StatefulWidget {
  const PanelWindow({
    super.key,
    required this.panel,
    required this.app,
    required this.changes,
    required this.wrap,
    required this.carry,
    required this.notices,
    required this.bodyKey,
    required this.onBack,
    this.selectable = true,
  });

  /// The frame's `selectableText`: the window is not below the frame.
  final bool selectable;

  final ShellPanel? Function() panel;
  final BuildContext? Function() app;
  final Listenable changes;

  /// The app's own widgets to put around the window's content, given [app].
  final Widget Function(BuildContext app, Widget child)? Function() wrap;

  /// Puts what `ShellFrame.of` finds around the window's content.
  final Widget Function(Widget child) carry;

  /// The frame's notices, whose times the window's own queue keeps.
  final ShellNotices Function() notices;

  /// The key the body keeps its state by between the frame and the window, or null while the body is
  /// still in the frame.
  final GlobalKey? Function() bodyKey;
  final VoidCallback onBack;

  @override
  State<PanelWindow> createState() => _PanelWindowState();
}

class _PanelWindowState extends State<PanelWindow> {
  late final _notices = () {
    final frame = widget.notices();
    return ShellNotices(
      durations: frame.durations,
      actionDuration: frame.actionDuration,
    );
  }();

  final _routes = FocusingRoutes(() {});
  Widget _drawn = const SizedBox.shrink();

  @override
  void initState() {
    super.initState();
    widget.changes.addListener(_changed);
  }

  @override
  void didUpdateWidget(PanelWindow old) {
    super.didUpdateWidget(old);
    if (old.changes != widget.changes) {
      old.changes.removeListener(_changed);
      widget.changes.addListener(_changed);
    }
  }

  @override
  void dispose() {
    widget.changes.removeListener(_changed);
    _notices.dispose();
    super.dispose();
  }

  void _changed() {
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final panel = widget.panel();
    final app = widget.app();
    if (panel == null) return const SizedBox.shrink();
    // The frame is on its way out, or to another place: what was drawn stays until it is known which.
    if (app == null) return _drawn;
    final words = ShellWords.of(app);
    final body = Builder(
      builder: (context) => _windowContent(context, panel, words),
    );
    Widget content = Shortcuts(
      shortcuts: WidgetsApp.defaultShortcuts,
      child: DefaultTextEditingShortcuts(
        child: Actions(
          actions: WidgetsApp.defaultActions,
          child: FocusTraversalGroup(
            // Dialogs and menus asked for in the window open there, over this one page.
            child: Navigator(
              requestFocus: false,
              observers: [_routes],
              pages: [_WindowPage(widget.wrap()?.call(app, body) ?? body)],
              onDidRemovePage: (_) {},
            ),
          ),
        ),
      ),
    );
    if (!widget.selectable) {
      content = PartText(selectable: false, child: content);
    }
    // The window's view is not under the app's MaterialApp: its theme, localizations, words and
    // direction come from the frame, and the text editing keys and a navigator are its own.
    return _drawn = Localizations.override(
      context: app,
      child: InheritedTheme.captureAll(
        app,
        ShellNoticesScope(
          notices: _notices,
          child: Directionality(
            textDirection: Directionality.of(app),
            child: widget.carry(content),
          ),
        ),
      ),
    );
  }

  Widget _windowContent(
    BuildContext context,
    ShellPanel panel,
    ShellWords words,
  ) {
    final tokens = LookTokens.of(context);
    return Material(
      color: tokens.surface,
      child: SafeArea(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            PanelBar(
              panel: panel,
              controls: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  if (panel.menu case final items?)
                    ToolMenu(
                      icon: Icons.more_horiz,
                      tooltip: words.panelMenu,
                      keys: panel.shortcuts[LayoutButton.menu],
                      items: items,
                    ),
                  ToolButton(
                    icon: Icons.input,
                    tooltip: words.panelBack,
                    onPressed: widget.onBack,
                  ),
                ],
              ),
            ),
            Divider(height: 1, color: tokens.border),
            Expanded(
              child: switch (widget.bodyKey()) {
                final key? => KeyedSubtree(
                  key: key,
                  child: Moved(child: panelBody(panel)),
                ),
                null => const SizedBox.expand(),
              },
            ),
            NoticeView(notices: _notices),
          ],
        ),
      ),
    );
  }
}

class _WindowPage extends Page<void> {
  const _WindowPage(this.child);

  final Widget child;

  @override
  Route<void> createRoute(BuildContext context) => PageRouteBuilder(
    settings: this,
    transitionDuration: Duration.zero,
    reverseTransitionDuration: Duration.zero,
    pageBuilder: (context, _, _) =>
        (ModalRoute.settingsOf(context)! as _WindowPage).child,
  );
}

/// For a navigator that asks no focus for itself: a route pushed over its first one takes the focus, and
/// [changed] is told of every change.
class FocusingRoutes extends NavigatorObserver {
  FocusingRoutes(this.changed);

  final VoidCallback changed;

  @override
  void didPush(Route<dynamic> route, Route<dynamic>? previousRoute) {
    if (previousRoute != null && route is ModalRoute) {
      SchedulerBinding.instance.addPostFrameCallback((_) {
        final context = route.subtreeContext;
        if (route.isActive && context != null && context.mounted) {
          FocusScope.of(context).requestFocus();
        }
      });
    }
    changed();
  }

  @override
  void didPop(Route<dynamic> route, Route<dynamic>? previousRoute) => changed();

  @override
  void didRemove(Route<dynamic> route, Route<dynamic>? previousRoute) =>
      changed();

  @override
  void didReplace({Route<dynamic>? newRoute, Route<dynamic>? oldRoute}) =>
      changed();
}
