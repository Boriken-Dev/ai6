import 'package:flutter/gestures.dart';
import 'package:flutter/widgets.dart';

import 'app_life.dart';

/// Keeps the content of a window as it is, and takes the pointer, the keys and a screen reader's actions from it, while the app ends
/// ([LifeStage.ending]).
class EndingArea extends StatefulWidget {
  const EndingArea({super.key, required this.child});

  final Widget child;

  @override
  State<EndingArea> createState() => _EndingAreaState();
}

class _EndingAreaState extends State<EndingArea> {
  final _down = <int>{};
  bool _ending = appLife.isEnding;

  @override
  void initState() {
    super.initState();
    appLife.stage.addListener(_changed);
  }

  void _changed() {
    if (appLife.isEnding == _ending) return;
    setState(() => _ending = !_ending);
    // A press that is held goes on to where it began, whatever is over it now.
    if (_ending) _down.forEach(GestureBinding.instance.cancelPointer);
  }

  @override
  void dispose() {
    appLife.stage.removeListener(_changed);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Listener(
    onPointerDown: (event) => _down.add(event.pointer),
    onPointerUp: (event) => _down.remove(event.pointer),
    onPointerCancel: (event) => _down.remove(event.pointer),
    child: ExcludeFocus(
      excluding: _ending,
      child: AbsorbPointer(absorbing: _ending, child: widget.child),
    ),
  );
}
