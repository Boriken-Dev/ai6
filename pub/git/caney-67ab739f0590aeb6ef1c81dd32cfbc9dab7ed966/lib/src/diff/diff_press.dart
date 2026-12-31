// A line of a DiffView that can be pressed: by a tap anywhere on it, a screen reader, or the keys, which the view has.
import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import '../look/look_tokens.dart';
import '../shell/focus_mark.dart';
import '../shell/reach.dart';
import '../text_marks.dart';

class DiffPressable extends StatefulWidget {
  const DiffPressable({
    super.key,
    required this.at,
    required this.built,
    required this.current,
    required this.lines,
    required this.label,
    required this.onDown,
    required this.onTap,
    required this.onRead,
    required this.builder,
  });

  /// Its place in the diff: the widget's key holds it, so a state stands for one line.
  final int at;

  /// Where each line that is built is found, by [at].
  final Map<int, BuildContext> built;

  /// The line the keys are at, and what has them for all the lines.
  final ValueListenable<int?> current;
  final FocusNode lines;

  /// What a screen reader hears.
  final String label;

  /// A pointer came down on it, a tap ended there, and a screen reader's tap.
  final VoidCallback onDown, onTap, onRead;

  /// The line, [hovered] by a pointer, [ringed] where the keys are at it and the focus is marked.
  final Widget Function(bool hovered, bool ringed) builder;

  @override
  State<DiffPressable> createState() => _DiffPressableState();
}

class _DiffPressableState extends State<DiffPressable> {
  bool _hovered = false;
  bool _on = false, _ringed = false;

  @override
  void initState() {
    super.initState();
    watchFocus();
    widget.built[widget.at] = context;
    widget.current.addListener(_heard);
    widget.lines.addListener(_heard);
    focusMarkChanges.addListener(_heard);
    _read();
  }

  @override
  void dispose() {
    widget.current.removeListener(_heard);
    widget.lines.removeListener(_heard);
    focusMarkChanges.removeListener(_heard);
    // Another may stand for the line by now.
    if (identical(widget.built[widget.at], context)) {
      widget.built.remove(widget.at);
    }
    super.dispose();
  }

  void _read() {
    _on = widget.current.value == widget.at && widget.lines.hasPrimaryFocus;
    _ringed = _on && focusMarked;
  }

  /// Every line hears of each step: only the two that change are built again.
  void _heard() {
    final (on, ringed) = (_on, _ringed);
    _read();
    if (on != _on || ringed != _ringed) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final ring = focusSide(
      {if (_ringed) WidgetState.focused},
      LookTokens.of(context).focus,
      ShellReach.of(context).ring,
    );
    // No `enabled`: a selection area leaves alone what says it, and a drag from a line selects.
    return Semantics(
      container: true,
      button: true,
      focusable: true,
      focused: _on,
      label: widget.label,
      onTap: widget.onRead,
      excludeSemantics: true,
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        onEnter: (_) => setState(() => _hovered = true),
        onExit: (_) => setState(() => _hovered = false),
        child: Listener(
          onPointerDown: (event) {
            if (event.buttons == kPrimaryButton) widget.onDown();
          },
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            excludeFromSemantics: true,
            onTap: widget.onTap,
            child: MetaData(
              metaData: TextMark.line,
              behavior: HitTestBehavior.translucent,
              // Under an app's own selection area too, the pointer is the line's.
              child: DefaultSelectionStyle.merge(
                mouseCursor: MouseCursor.defer,
                child: DecoratedBox(
                  position: DecorationPosition.foreground,
                  decoration: BoxDecoration(
                    border: ring == null ? null : Border.fromBorderSide(ring),
                  ),
                  child: widget.builder(_hovered, _ringed),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
