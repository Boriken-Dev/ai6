import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'focus_ring.dart';
import 'notice_room.dart';
import 'notices.dart';
import 'reach.dart';
import 'tool_button.dart';

/// The button that floats, and what is around it.
const _height = 56.0, _edge = 16.0;

/// The one action of a page, said once. On a narrow window it is a button at the thumb, over the bottom corner of
/// [child]; wider, and where arrows steer, it stands in the row of tools of the `TableFilterBar` below.
class PageAction extends StatefulWidget {
  const PageAction({
    super.key,
    required this.label,
    required this.icon,
    required this.onPressed,
    required this.child,
    this.floatBelow = 600,
  });

  final String label;
  final IconData icon;

  /// Null where it cannot be done now: the button stands, disabled.
  final VoidCallback? onPressed;

  /// The page. It gets the whole of the room there is.
  final Widget child;

  /// The width of its own room under which the button floats. With no filter bar below, it floats at any width.
  final double floatBelow;

  /// The room a list under [context] keeps below its last row, so that the button covers none of it; 0 where no
  /// button floats. An `ItemTable` that scrolls keeps it by itself.
  static double roomUnderOf(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<PageActionScope>()?.room ?? 0;

  @override
  State<PageAction> createState() => PageActionState();
}

/// Not exported: what the row of tools asks of the [PageAction] above it.
class PageActionState extends State<PageAction> with WidgetsBindingObserver {
  /// The row of tools that has the action.
  Object? _row;

  /// Whether the first frame is over, so that every row below has said it is there.
  bool _settled = false;
  bool _keyboard = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _later(() => _settled = true);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _keyboard = View.of(context).viewInsets.bottom > 0;
  }

  @override
  void didChangeMetrics() {
    // The view's own insets: a Scaffold takes them out of the MediaQuery.
    final up = View.of(context).viewInsets.bottom > 0;
    if (up != _keyboard) setState(() => _keyboard = up);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  void _later(VoidCallback change) =>
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) setState(change);
      });

  /// Whether [row] is the one to draw the action: the first that asks.
  bool claim(Object row) {
    if (_row == null) {
      _row = row;
      _later(() {});
    }
    return _row == row;
  }

  void release(Object row) {
    if (_row != row) return;
    _row = null;
    _later(() {});
  }

  Widget _floating(BuildContext context, double room) {
    final look = LookTokens.of(context);
    final radius = BorderRadius.circular(look.radius);
    return FocusRing(
      radius: radius,
      child: ConstrainedBox(
        constraints: BoxConstraints(maxWidth: room),
        child: FilledButton.icon(
          onPressed: widget.onPressed,
          icon: Icon(widget.icon),
          label: Text(
            widget.label,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
          style: FilledButton.styleFrom(
            backgroundColor: look.accent,
            foregroundColor: look.onAccent,
            elevation: 4,
            minimumSize: const Size(_height, _height),
            shape: RoundedRectangleBorder(borderRadius: radius),
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, room) {
      final inRow = byArrows(context) || room.maxWidth >= widget.floatBelow;
      final floats = !inRow || (_settled && _row == null);
      final under = MediaQuery.paddingOf(context).bottom;
      final notices = ShellNotices.maybeOf(context);
      return PageActionScope(
        action: widget,
        state: this,
        inRow: inRow,
        room: floats && !_keyboard ? _height + 2 * _edge + under : 0,
        child: Stack(
          fit: StackFit.expand,
          children: [
            widget.child,
            if (floats && !_keyboard)
              ValueListenableBuilder(
                valueListenable: notices == null
                    ? const AlwaysStoppedAnimation(0.0)
                    : noticeRoom(notices),
                builder: (context, lift, child) => PositionedDirectional(
                  end: _edge,
                  // The card has room of its own around it.
                  bottom: lift > 0 ? lift + 8 : _edge + under,
                  child: child!,
                ),
                child: _floating(context, room.maxWidth - 2 * _edge),
              ),
          ],
        ),
      );
    },
  );
}

/// Not exported.
class PageActionScope extends InheritedWidget {
  const PageActionScope({
    super.key,
    required this.action,
    required this.state,
    required this.inRow,
    required this.room,
    required super.child,
  });

  final PageAction action;
  final PageActionState state;

  /// Whether the row of tools draws the action.
  final bool inRow;
  final double room;

  /// The action as the end of a row of tools: a [ToolButton] in a [folded] one.
  Widget button(BuildContext context, {required bool folded}) {
    if (folded) {
      return ToolButton(
        icon: action.icon,
        tooltip: action.label,
        onPressed: action.onPressed,
      );
    }
    final look = LookTokens.of(context);
    final radius = BorderRadius.circular(look.controlRadius);
    return FocusRing(
      radius: radius,
      child: FilledButton.icon(
        onPressed: action.onPressed,
        icon: Icon(action.icon, size: ToolButton.iconSizeOf(context)),
        label: Text(action.label),
        style: FilledButton.styleFrom(
          backgroundColor: look.accent,
          foregroundColor: look.onAccent,
          visualDensity: look.density,
          shape: RoundedRectangleBorder(borderRadius: radius),
        ),
      ),
    );
  }

  @override
  bool updateShouldNotify(PageActionScope oldWidget) =>
      action.label != oldWidget.action.label ||
      action.icon != oldWidget.action.icon ||
      action.onPressed != oldWidget.action.onPressed ||
      inRow != oldWidget.inRow ||
      room != oldWidget.room;
}
