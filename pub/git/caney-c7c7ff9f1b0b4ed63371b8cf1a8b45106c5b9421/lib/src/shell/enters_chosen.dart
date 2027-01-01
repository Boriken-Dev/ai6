// A group of controls of which one is chosen. caney's own: no library exports it.
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

/// Where Tab or an arrow brings the focus into [child] from outside, it goes on to the control with the [Chosen] that
/// is chosen. Within [child] the keys go where they say, and a focus that the app gives stays where it was put.
///
/// [child] is one piece for Tab: in two, with another control between, coming into the second would lead back to the
/// first for ever.
class EntersChosen extends StatelessWidget {
  const EntersChosen({super.key, required this.child});

  final Widget child;

  static final _keys = {
    LogicalKeyboardKey.tab,
    LogicalKeyboardKey.arrowUp,
    LogicalKeyboardKey.arrowDown,
    LogicalKeyboardKey.arrowLeft,
    LogicalKeyboardKey.arrowRight,
  };

  static void _enter(BuildContext context) {
    // The key that moved the focus is still down.
    if (!HardwareKeyboard.instance.logicalKeysPressed.any(_keys.contains)) {
      return;
    }
    Element? chosen;
    void visit(Element element) {
      if (chosen != null) return;
      if (element.widget case Chosen(chosen: true)) chosen = element;
      element.visitChildElements(visit);
    }

    context.visitChildElements(visit);
    final found = chosen;
    if (found == null) return;
    // The control's own: the nearest above what it shows.
    final node = Focus.maybeOf(found, createDependency: false);
    if (node == null || !node.canRequestFocus || node.hasPrimaryFocus) return;
    for (final policy in const [
      ScrollPositionAlignmentPolicy.keepVisibleAtEnd,
      ScrollPositionAlignmentPolicy.keepVisibleAtStart,
    ]) {
      FocusTraversalPolicy.defaultTraversalRequestFocusCallback(
        node,
        alignmentPolicy: policy,
      );
    }
  }

  @override
  Widget build(BuildContext context) => FocusTraversalGroup(
    // The one around it: a policy of its own would forget where an arrow came from.
    policy: FocusTraversalGroup.maybeOf(context),
    child: Focus(
      canRequestFocus: false,
      skipTraversal: true,
      includeSemantics: false,
      onFocusChange: (has) {
        if (has) _enter(context);
      },
      child: child,
    ),
  );
}

/// Whether [node] is the control that shows the [Chosen] which is chosen.
bool isChosenControl(FocusNode node) {
  var found = false;
  void visit(Element element) {
    if (found) return;
    if (element.widget case Chosen(chosen: true)) found = true;
    element.visitChildElements(visit);
  }

  node.context?.visitChildElements(visit);
  return found;
}

/// The chosen one of [nodes] in the [EntersChosen] that [node] is in, else [node].
FocusNode chosenBeside(FocusNode node, Iterable<FocusNode> nodes) {
  EntersChosen? of(FocusNode node) =>
      node.context?.findAncestorWidgetOfExactType<EntersChosen>();
  final group = of(node);
  if (group == null || isChosenControl(node)) return node;
  return nodes
          .where((other) => of(other) == group && isChosenControl(other))
          .firstOrNull ??
      node;
}

/// What a control of an [EntersChosen] shows, and whether that control is the chosen one.
class Chosen extends StatelessWidget {
  const Chosen(this.chosen, {super.key, required this.child});

  final bool chosen;
  final Widget child;

  @override
  Widget build(BuildContext context) => child;
}
