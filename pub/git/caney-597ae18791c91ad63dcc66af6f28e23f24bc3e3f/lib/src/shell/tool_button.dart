import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/gestures.dart' show PointerDeviceKind;
import 'package:flutter/semantics.dart' show CustomSemanticsAction;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import '../text_marks.dart';
import '../web/browser_menu.dart' show NoBrowserMenu, holdBrowserMenu;
import 'edges.dart' show fieldOf;
import 'focus_mark.dart';
import 'focus_ring.dart';
import 'menu_back.dart';
import 'reach.dart';
import 'shell_look.dart';
import 'shell_words.dart';

/// How far [LookTokens.density] is from a touch screen's: 0 for a finger, 1 for a pointer.
double compactnessOf(BuildContext context) =>
    (-LookTokens.of(context).density.vertical / 2).clamp(0.0, 1.0);

/// Round a bar which has the room a finger's press needs: a [ToolButton] below it that is a finger's size is pressed
/// in 48 a side, and drawn as ever. caney's own: no library exports it.
class FingerTargets extends InheritedWidget {
  const FingerTargets({super.key, required super.child});

  @override
  bool updateShouldNotify(FingerTargets old) => false;
}

/// A small button for a bar of tools: an icon with a tooltip, 28 logical pixels a side for a pointer and 40 for
/// a finger, by [LookTokens.density].
///
/// The icon's size is [ShellLook.toolIconSize] where the look says one.
class ToolButton extends StatelessWidget {
  const ToolButton({
    super.key,
    required this.icon,
    required this.tooltip,
    required this.onPressed,
    this.keys,
    this.selected,
    this.focusNode,
    this.autofocus = false,
    this.size,
    this.iconSize,
    this.color,
  });

  final IconData icon;

  /// What it does, for a pointer and a screen reader.
  final String tooltip;

  /// Null: off.
  final VoidCallback? onPressed;

  /// The keys that do the same, shown in the tooltip.
  final String? keys;

  /// Whether what it turns on is on; null for a button that turns nothing on.
  final bool? selected;

  final FocusNode? focusNode;

  /// Whether it has the focus where nothing else has it yet, as [Focus.autofocus].
  final bool autofocus;

  /// Its side, and its icon's size: null for [sizeOf] and [iconSizeOf]. It grows where the icon does not fit.
  final double? size, iconSize;

  /// The icon's colour while the button is not [selected], in place of [LookTokens.muted].
  final Color? color;

  /// The side of one where [context] is.
  static double sizeOf(BuildContext context) =>
      math.max(40 - 12 * compactnessOf(context), iconSizeOf(context) + 4);

  @override
  Widget build(BuildContext context) {
    final look = LookTokens.of(context);
    final icons = iconSize ?? iconSizeOf(context);
    final side = math.max(size ?? sizeOf(context), icons + 4);
    final resting = color ?? look.muted;
    final radius = BorderRadius.circular(look.controlRadius * .75);
    final roomy =
        side >= 40 &&
        context.dependOnInheritedWidgetOfExactType<FingerTargets>() != null;
    return FocusRing(
      radius: radius,
      // Round what is drawn, not round all that takes a press.
      inset: roomy ? math.max(0, (kMinInteractiveDimension - side) / 2) : 0,
      child: IconButton(
        focusNode: focusNode,
        autofocus: autofocus,
        tooltip: keys == null
            ? tooltip
            : ShellWords.of(context).withKeys(tooltip, keys!),
        isSelected: selected,
        onPressed: onPressed,
        style: ButtonStyle(
          // The ring is its mark.
          side: const WidgetStatePropertyAll(BorderSide.none),
          fixedSize: WidgetStatePropertyAll(Size.square(side)),
          minimumSize: WidgetStatePropertyAll(Size.square(side)),
          padding: const WidgetStatePropertyAll(EdgeInsets.zero),
          iconSize: WidgetStatePropertyAll(icons),
          visualDensity: VisualDensity.standard,
          tapTargetSize: roomy
              ? MaterialTapTargetSize.padded
              : MaterialTapTargetSize.shrinkWrap,
          shape: WidgetStatePropertyAll(
            RoundedRectangleBorder(borderRadius: radius),
          ),
          backgroundColor: WidgetStateProperty.resolveWith(
            (states) => states.contains(WidgetState.selected)
                ? ShellLook.of(context).selected
                : null,
          ),
          foregroundColor: WidgetStateProperty.resolveWith(
            (states) => states.contains(WidgetState.disabled)
                ? resting.withValues(alpha: .5)
                : states.contains(WidgetState.selected)
                ? look.accent
                : resting,
          ),
        ),
        icon: Icon(icon),
      ),
    );
  }

  /// The size of the icon in one where [context] is.
  static double iconSizeOf(BuildContext context) =>
      Theme.of(context).extension<ShellLook>()?.toolIconSize ??
      18 - 2 * compactnessOf(context);
}

/// An entry of a menu of the shell: a tab's, a panel's, a [ToolMenu]'s.
@immutable
class ShellMenuItem {
  const ShellMenuItem({
    required this.label,
    required this.onPressed,
    this.icon,
    this.checked,
    this.keys,
    this.trailing,
    this.semanticsLabel,
  }) : _divides = false;

  /// A line between two groups.
  const ShellMenuItem.divider()
    : label = '',
      onPressed = null,
      icon = null,
      checked = null,
      keys = null,
      trailing = null,
      semanticsLabel = null,
      _divides = true;

  final String label;

  /// Null: shown, and off. It runs in the click itself, so it may open a window or a link.
  final VoidCallback? onPressed;

  final IconData? icon;

  /// Whether it is the one in effect, drawn as a check mark in place of [icon]; null where nothing is chosen.
  final bool? checked;

  /// The keys that do the same.
  final String? keys;

  /// At the end, after [keys].
  final Widget? trailing;

  /// What a screen reader says in place of [label].
  final String? semanticsLabel;

  final bool _divides;
}

/// The entries of a menu, asked for as it opens; they may come later.
typedef ShellMenuItems = FutureOr<List<ShellMenuItem>> Function();

/// A [ToolButton] that opens a menu of [items], read at each press. While they are on their way the menu says so.
class ToolMenu extends StatelessWidget {
  const ToolMenu({
    super.key,
    required this.icon,
    required this.tooltip,
    required this.items,
    this.keys,
  });

  final IconData icon;
  final String tooltip;
  final ShellMenuItems items;

  /// The keys that open it, shown in the tooltip.
  final String? keys;

  @override
  Widget build(BuildContext context) => MenuAt(
    ofButton: true,
    builder: (context, menu, node) => ToolButton(
      icon: icon,
      tooltip: tooltip,
      keys: keys,
      focusNode: node,
      onPressed: () => menu.toggle(items),
    ),
  );
}

/// [child] with a menu of [items]: the right button and a held finger open it where they are, the menu key and Shift+F10 under
/// the control in [child] that has the focus, and a screen reader by an action with a name.
///
/// Of two, one in the other, the inner has its menu. What in [child] answers the right button or a held finger itself, such as
/// text that can be selected, keeps it.
class MenuArea extends StatelessWidget {
  const MenuArea({super.key, required this.items, required this.child});

  /// Read as the menu opens, as those of a [ToolMenu]: one list may serve both.
  final ShellMenuItems items;

  /// Has something that takes the focus, or the keys reach no menu.
  final Widget child;

  @override
  Widget build(BuildContext context) => MenuAt(
    builder: (context, menu, _) => Semantics(
      container: true,
      customSemanticsActions: menuAction(context, () => menu.openUnder(items)),
      child: Focus(
        canRequestFocus: false,
        skipTraversal: true,
        includeSemantics: false,
        onKeyEvent: (_, event) {
          if (!asksForMenu(event)) return KeyEventResult.ignored;
          if (event is KeyDownEvent) {
            menu.openUnder(items, FocusManager.instance.primaryFocus?.rect);
          }
          return KeyEventResult.handled;
        },
        child: MenuPress(onMenu: (at) => menu.openAt(items, at), child: child),
      ),
    ),
  );
}

/// The menu key or Shift+F10, held too.
bool asksForMenu(KeyEvent event) =>
    event is! KeyUpEvent &&
    (event.logicalKey == LogicalKeyboardKey.contextMenu ||
        event.logicalKey == LogicalKeyboardKey.f10 &&
            HardwareKeyboard.instance.isShiftPressed);

/// How a screen reader opens a menu that has no button of its own.
Map<CustomSemanticsAction, VoidCallback> menuAction(
  BuildContext context,
  VoidCallback open,
) => {CustomSemanticsAction(label: ShellWords.of(context).openMenu): open};

/// Tells where in the window the right button or a held finger asks for a menu.
class MenuPress extends StatelessWidget {
  const MenuPress({super.key, required this.onMenu, required this.child});

  final ValueChanged<Offset> onMenu;
  final Widget child;

  @override
  Widget build(BuildContext context) => GestureDetector(
    // The whole room of the child, what is drawn there or not.
    behavior: HitTestBehavior.translucent,
    excludeFromSemantics: true,
    supportedDevices: const {
      PointerDeviceKind.touch,
      PointerDeviceKind.stylus,
      PointerDeviceKind.invertedStylus,
    },
    onLongPressStart: (at) => onMenu(at.globalPosition),
    child: GestureDetector(
      behavior: HitTestBehavior.translucent,
      excludeFromSemantics: true,
      onSecondaryTapUp: (at) => onMenu(at.globalPosition),
      child: MetaData(
        metaData: TextMark.menu,
        behavior: HitTestBehavior.translucent,
        child: NoBrowserMenu(child: child),
      ),
    ),
  );
}

/// A place a menu opens from: under what [builder] draws, or at a point of it.
class MenuAt extends StatefulWidget {
  const MenuAt({super.key, this.ofButton = false, required this.builder});

  /// What is drawn here is a button that opens the menu, and a press on it is not one beside the menu: the button closes it.
  /// Without it a press here closes the menu as one anywhere else does.
  final bool ofButton;

  final Widget Function(BuildContext context, MenuAtState menu, FocusNode node)
  builder;

  @override
  State<MenuAt> createState() => MenuAtState();
}

class MenuAtState extends State<MenuAt> {
  static const _leastWidth = 160.0;

  final _menu = MenuController();
  final _node = FocusNode(debugLabel: 'menu button');
  List<ShellMenuItem>? _items;
  bool _failed = false;

  /// The latest question: an answer to an earlier one is dropped.
  Object? _asked;

  @override
  void dispose() {
    _shown(false);
    _node.dispose();
    super.dispose();
  }

  bool _hears = false;

  /// The first entry takes the focus: with arrows alone nothing else brings it into the menu.
  bool _enters = false;

  /// Where the keyboard was as the menu opened: it goes back there, and not to the button a pointer pressed.
  FocusNode? _before;

  /// Escape closes a menu that a press opened too, when the focus is still where the person was working.
  void _shown(bool open) {
    if (open == _hears) return;
    _hears = open;
    open
        ? FocusManager.instance.addEarlyKeyEventHandler(_escape)
        : FocusManager.instance.removeEarlyKeyEventHandler(_escape);
  }

  void _return() {
    if (_before case final before? when before.context?.mounted ?? false) {
      before.requestFocus();
    }
    _before = null;
  }

  void _chosen() {
    _menu.close();
    _return();
    FocusManager.instance.applyFocusChangesIfNeeded();
  }

  KeyEventResult _escape(KeyEvent event) {
    if (event is! KeyDownEvent ||
        event.logicalKey != LogicalKeyboardKey.escape) {
      return KeyEventResult.ignored;
    }
    _menu.close();
    return KeyEventResult.handled;
  }

  /// Opens at [global], a point of the window.
  void openAt(ShellMenuItems items, Offset global) => open(
    items,
    position: (context.findRenderObject()! as RenderBox).globalToLocal(global),
  );

  /// Opens under [at], a place in the window, or under all that is drawn here.
  void openUnder(ShellMenuItems items, [Rect? at]) {
    final box = context.findRenderObject()! as RenderBox;
    final under = at ?? box.localToGlobal(Offset.zero) & box.size;
    final x = Directionality.of(context) == TextDirection.ltr
        ? under.left + 8
        : math.max(under.left, under.right - 8 - _leastWidth);
    openAt(items, Offset(x, under.bottom));
    _enters = byArrows(context);
  }

  void toggle(ShellMenuItems items) =>
      _menu.isOpen ? _menu.close() : open(items);

  void open(ShellMenuItems items, {Offset? position}) {
    final asked = _asked = Object();
    void answer(List<ShellMenuItem>? given) {
      if (!mounted || _asked != asked) return;
      setState(() {
        _items = given;
        _failed = given == null;
      });
    }

    final given = items();
    setState(() {
      _failed = false;
      _items = given is Future<List<ShellMenuItem>> ? null : given;
    });
    if (given is Future<List<ShellMenuItem>>) {
      unawaited(
        given.then(
          answer,
          onError: (Object error, StackTrace stack) {
            FlutterError.reportError(
              FlutterErrorDetails(
                exception: error,
                stack: stack,
                library: 'caney',
                context: ErrorDescription('while asking for a menu\'s entries'),
              ),
            );
            answer(null);
          },
        ),
      );
    }
    // The menu key brings the browser's own menu as the right button does.
    holdBrowserMenu(context);
    _before = FocusManager.instance.primaryFocus;
    _enters = false;
    _menu.open(position: position);
  }

  List<Widget> _children(BuildContext context) {
    final words = ShellWords.of(context);
    final style = menuRowStyle(context, _leastWidth);
    final first = _enters
        ? _items?.where((item) => item.onPressed != null).firstOrNull
        : null;
    Widget row(ShellMenuItem item) => MenuRow(
      item: item,
      style: style,
      close: _chosen,
      enters: identical(item, first),
    );
    Widget says(String text) => MenuItemButton(
      style: style,
      onPressed: null,
      child: Semantics(liveRegion: true, child: Text(text)),
    );
    return switch (_items) {
      null => [says(_failed ? words.menuFailed : words.menuLoading)],
      [] => [says(words.menuEmpty)],
      final items => [
        for (final item in items)
          if (item._divides)
            Divider(height: 9, color: LookTokens.of(context).border)
          else
            row(item),
      ],
    };
  }

  @override
  Widget build(BuildContext context) => widget.ofButton
      ? _anchor(context, (context) => widget.builder(context, this, _node))
      // Behind what is drawn and not around it: a [MenuAnchor] counts all it is around, menus in there too, as its menu's own.
      : Stack(
          clipBehavior: Clip.none,
          fit: StackFit.passthrough,
          children: [
            Positioned.fill(
              child: _anchor(context, (_) => const SizedBox.expand()),
            ),
            widget.builder(context, this, _node),
          ],
        );

  Widget _anchor(BuildContext context, WidgetBuilder child) =>
      SelectionContainer.disabled(child: _menuAnchor(context, child));

  Widget _menuAnchor(BuildContext context, WidgetBuilder child) =>
      BackMenuAnchor(
        controller: _menu,
        childFocusNode: _node,
        menuChildren: _children(context),
        onOpen: () => _shown(true),
        onClose: () {
          _shown(false);
          _asked = null;
          // An entry that ran, or a press elsewhere, may have put the keyboard where it belongs now.
          FocusManager.instance.applyFocusChangesIfNeeded();
          if (_node.hasPrimaryFocus) _return();
          _before = null;
        },
        builder: (context, _, _) => child(context),
      );
}

/// The size and text of a [MenuRow] at least [width] wide.
ButtonStyle menuRowStyle(BuildContext context, double width) => ButtonStyle(
  minimumSize: WidgetStatePropertyAll(
    Size(width, ToolButton.sizeOf(context) + 4),
  ),
  padding: const WidgetStatePropertyAll(EdgeInsets.symmetric(horizontal: 12)),
  visualDensity: VisualDensity.standard,
  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
  textStyle: WidgetStatePropertyAll(Theme.of(context).textTheme.bodyMedium),
);

/// One [ShellMenuItem] of an open menu. Not a [MenuItemButton], which runs its callback a frame after the click:
/// a browser may not count that as the click any more.
class MenuRow extends StatefulWidget {
  const MenuRow({
    super.key,
    required this.item,
    required this.style,
    required this.close,
    this.enters = false,
    this.fills = false,
  });

  final ShellMenuItem item;
  final ButtonStyle style;

  /// Takes the focus once it is there.
  final bool enters;

  /// The label has all the width that is left, in a menu as wide as its longest. A pointer over the row leaves the
  /// focus in a field that is being typed in.
  final bool fills;

  /// Closes the menu and gives the keyboard back, before the entry runs and may take it elsewhere.
  final VoidCallback close;

  @override
  State<MenuRow> createState() => _MenuRowState();
}

class _MenuRowState extends State<MenuRow> {
  final _node = FocusNode(debugLabel: 'menu entry');

  @override
  void initState() {
    super.initState();
    if (!widget.enters) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _node.requestFocus();
    });
  }

  @override
  void dispose() {
    _node.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final item = widget.item;
    final look = LookTokens.of(context);
    final small = Theme.of(context).textTheme.bodySmall
        ?.copyWith(color: look.muted);
    return MergeSemantics(
      child: Semantics(
        checked: item.checked,
        child: MouseRegion(
          // Not the button's onHover, which a scroll under a still pointer calls too.
          onHover: (_) {
            if (_node.hasPrimaryFocus) return;
            if (widget.fills &&
                fieldOf(FocusManager.instance.primaryFocus) != null) {
              return;
            }
            _node.requestFocus();
          },
          child: TextButton(
            focusNode: _node,
            style: widget.style
                .merge(MenuItemButton.styleFrom())
                .merge(
                  ButtonStyle(
                    foregroundColor: WidgetStateProperty.resolveWith(
                      (states) => states.contains(WidgetState.disabled)
                          ? look.muted.withValues(alpha: .6)
                          : look.text,
                    ),
                    shape: const WidgetStatePropertyAll(
                      RoundedRectangleBorder(),
                    ),
                    // The tint of what has the focus is not seen from across a room.
                    side: WidgetStateProperty.resolveWith(
                      (states) => focusSide(
                        states,
                        look.focus,
                        ShellReach.of(context).ring,
                      ),
                    ),
                    alignment: AlignmentDirectional.centerStart,
                  ),
                ),
            onPressed: item.onPressed == null
                ? null
                : () {
                    widget.close();
                    item.onPressed!();
                  },
            child: Row(
              children: [
                SizedBox(
                  width: 28,
                  child: Align(
                    alignment: AlignmentDirectional.centerStart,
                    child: Icon(switch (item.checked) {
                      true => Icons.check,
                      false => null,
                      null => item.icon,
                    }, size: 16),
                  ),
                ),
                Flexible(
                  fit: widget.fills ? FlexFit.tight : FlexFit.loose,
                  child: Text(item.label, semanticsLabel: item.semanticsLabel),
                ),
                if (!widget.fills) const Spacer(),
                if (item.keys case final keys?)
                  Padding(
                    padding: const EdgeInsetsDirectional.only(start: 16),
                    child: Text(keys, style: small),
                  ),
                if (item.trailing case final trailing?)
                  Padding(
                    padding: const EdgeInsetsDirectional.only(start: 12),
                    child: ExcludeSemantics(child: trailing),
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
