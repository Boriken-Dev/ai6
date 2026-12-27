import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'reach.dart';

/// A ring in the accent colour, [ShellReach.ring] wide, around [child] while it, or anything in it, has the
/// keyboard focus and the person is using a keyboard or a remote.
class FocusRing extends StatefulWidget {
  const FocusRing({super.key, required this.radius, required this.child});

  final BorderRadius radius;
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
    final ring = _focused && marksFocus(context);
    return Focus(
      focusNode: _node,
      // The focusable node inside reports its own.
      includeSemantics: false,
      onFocusChange: _follow,
      child: DecoratedBox(
        position: DecorationPosition.foreground,
        decoration: BoxDecoration(
          borderRadius: widget.radius,
          border: ring
              ? Border.all(
                  color: LookTokens.of(context).accent,
                  width: ShellReach.of(context).ring,
                )
              : null,
        ),
        child: widget.child,
      ),
    );
  }
}
