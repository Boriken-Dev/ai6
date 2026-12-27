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
  bool _focused = false;

  @override
  Widget build(BuildContext context) {
    final ring = _focused && marksFocus(context);
    // It never takes the focus itself, so it says nothing of it to the semantics tree: the focusable
    // node inside reports its own.
    return Focus(
      canRequestFocus: false,
      skipTraversal: true,
      includeSemantics: false,
      onFocusChange: (focused) => setState(() => _focused = focused),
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
