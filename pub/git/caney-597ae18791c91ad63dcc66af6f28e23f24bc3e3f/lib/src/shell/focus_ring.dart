import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'focus_mark.dart';
import 'reach.dart';

/// For the `side` of a button of caney's: a ring in [LookTokens.focus], [ShellReach.ring] wide, while it has the focus
/// and that is marked ([focusMarked]). Null, which leaves the side to [themed], at rest and where that theme marks the
/// focus itself. A [filled] button has the ring apart from it, so that it is not lost against the fill.
WidgetStateProperty<BorderSide?> ringSide(
  BuildContext context, {
  ButtonStyle? themed,
  bool filled = false,
}) {
  final look = LookTokens.of(context), width = ShellReach.of(context).ring;
  final color = filled ? focusOnAccent(look) : look.focus;
  return WidgetStateProperty.resolveWith((states) {
    final ring = focusSide(
      states,
      color,
      width,
      strokeAlign: filled ? 3 : BorderSide.strokeAlignInside,
    );
    final own = themed?.side;
    if (ring != null &&
        own != null &&
        own.resolve(states) !=
            own.resolve({...states}..remove(WidgetState.focused))) {
      return null;
    }
    return ring;
  });
}

/// A ring in [LookTokens.focus], [ShellReach.ring] wide, around [child] while it, or anything in it, has the
/// keyboard focus and that is marked ([focusMarked]).
class FocusRing extends StatefulWidget implements ShowsFocusMark {
  const FocusRing({
    super.key,
    required this.radius,
    this.shown = true,
    this.inset = 0,
    required this.child,
  });

  final BorderRadius radius;

  /// False to draw none, and keep what is inside where it is.
  final bool shown;

  /// How far inside [child]'s edges it is drawn.
  final double inset;
  final Widget child;

  @override
  State<FocusRing> createState() => _FocusRingState();
}

class _FocusRingState extends State<FocusRing> {
  // It never takes the focus itself.
  final _node = FocusNode(
    debugLabel: 'FocusRing',
    canRequestFocus: false,
    skipTraversal: true,
  );
  bool _focused = false;

  @override
  void initState() {
    super.initState();
    // Before a press on what is inside brings it the focus.
    watchFocus();
    // What is inside may come with the focus, from another place in the tree, and nothing tells of that.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _follow(_node.hasFocus);
    });
  }

  @override
  void dispose() {
    _node.dispose();
    super.dispose();
  }

  void _follow(bool focused) {
    if (focused != _focused) setState(() => _focused = focused);
  }

  @override
  Widget build(BuildContext context) {
    final ring = focusSide(
      {if (_focused && widget.shown) WidgetState.focused},
      LookTokens.of(context).focus,
      ShellReach.of(context).ring,
    );
    final Decoration around = BoxDecoration(
      borderRadius: widget.radius,
      border: ring == null ? null : Border.fromBorderSide(ring),
    );
    return Focus(
      focusNode: _node,
      // The focusable node inside reports its own.
      includeSemantics: false,
      onFocusChange: _follow,
      child: DecoratedBox(
        position: DecorationPosition.foreground,
        decoration: widget.inset == 0 ? around : _Inside(around, widget.inset),
        child: widget.child,
      ),
    );
  }
}

/// [decoration] drawn [by] inside the box on every side.
class _Inside extends Decoration {
  const _Inside(this.decoration, this.by);

  final Decoration decoration;
  final double by;

  @override
  BoxPainter createBoxPainter([VoidCallback? onChanged]) => _InsidePainter(
    onChanged == null
        ? decoration.createBoxPainter()
        : decoration.createBoxPainter(onChanged),
    by,
  );
}

class _InsidePainter extends BoxPainter {
  _InsidePainter(this.painter, this.by);

  final BoxPainter painter;
  final double by;

  @override
  void paint(Canvas canvas, Offset offset, ImageConfiguration configuration) {
    final size = configuration.size!;
    painter.paint(
      canvas,
      offset + Offset(by, by),
      configuration.copyWith(
        size: Size(size.width - 2 * by, size.height - 2 * by),
      ),
    );
  }

  @override
  void dispose() {
    painter.dispose();
    super.dispose();
  }
}
