import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

/// Takes no press on [child] for a moment after it comes into view, so that the second press of a double click
/// does not press what has just appeared under it. For the button of a dialog that removes, opens or sends.
///
/// For [time], [child] takes no pointer, no key that presses (Enter, Space, a remote's OK, a pad's A) and no
/// action of a screen reader, and looks as always. A key held down never presses it, however long.
class HeldBack extends StatefulWidget {
  const HeldBack({
    super.key,
    required this.child,
    this.time = const Duration(milliseconds: 500),
  });

  final Widget child;

  /// Counted from the first time this is built.
  final Duration time;

  @override
  State<HeldBack> createState() => _HeldBackState();
}

final _presses = {
  LogicalKeyboardKey.enter,
  LogicalKeyboardKey.numpadEnter,
  LogicalKeyboardKey.space,
  LogicalKeyboardKey.select,
  LogicalKeyboardKey.gameButtonA,
};

class _HeldBackState extends State<HeldBack> {
  Timer? _wait;

  @override
  void initState() {
    super.initState();
    if (widget.time > Duration.zero) {
      _wait = Timer(widget.time, () => setState(() => _wait = null));
    }
  }

  @override
  void dispose() {
    _wait?.cancel();
    super.dispose();
  }

  KeyEventResult _key(FocusNode _, KeyEvent event) =>
      _presses.contains(event.logicalKey) &&
          (event is KeyRepeatEvent || (event is KeyDownEvent && _wait != null))
      ? KeyEventResult.handled
      : KeyEventResult.ignored;

  @override
  Widget build(BuildContext context) => Focus(
    canRequestFocus: false,
    skipTraversal: true,
    includeSemantics: false,
    onKeyEvent: _key,
    child: AbsorbPointer(absorbing: _wait != null, child: widget.child),
  );
}
