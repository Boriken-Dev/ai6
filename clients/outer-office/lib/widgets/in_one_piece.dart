import 'package:flutter/widgets.dart';

/// Tab goes through the controls of [child] one after the other, whatever lies beside them. A `SegmentedChoice` sends a
/// Tab that comes into it to its chosen segment: visited in two pieces, with a tall panel's controls in between, it would
/// send the focus back to where it was and keep it from all that follows.
class InOnePiece extends StatelessWidget {
  const InOnePiece({required this.child, super.key});

  final Widget child;

  @override
  Widget build(BuildContext context) => FocusTraversalGroup(child: child);
}
