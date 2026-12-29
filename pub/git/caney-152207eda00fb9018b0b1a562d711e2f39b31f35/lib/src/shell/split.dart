import 'dart:math' as math;

import 'package:flutter/gestures.dart'
    show DragStartBehavior, PointerDeviceKind;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'reach.dart';
import 'shell_words.dart';

const double _thickness = 9;

/// What the bar of a [SplitPane] takes of its room, and how wide a pointer takes hold of it, over both panes.
const double splitLine = 1;
const double _hold = 5;
const double _step = 16;

/// How wide a finger may take hold of the bar: more than it is drawn, over both panes.
const double _touch = 24;
const double _markLength = 32, _markWidth = 4;

/// The bar a [SplitPane]'s wider touch area moves.
class _Grip {
  _ResizeDividerState? bar;
}

/// A bar between two panes that the person drags, moves with the arrow keys (Shift for larger
/// steps), resets with Home or a double click, and adjusts with a screen reader.
///
/// [axis] is the axis the panes lie along: [Axis.horizontal] is a vertical bar between panes side
/// by side. It reports the distance the bar asked to move, positive toward the end of the axis
/// (right in left-to-right text, left in right-to-left, down for [Axis.vertical]), and leaves the
/// limits to its owner.
class ResizeDivider extends StatefulWidget {
  const ResizeDivider({
    super.key,
    this.axis = Axis.horizontal,
    this.label,
    this.value,
    this.increasedValue,
    this.decreasedValue,
    this.growsTowardEnd = true,
    this.step = _step,
    required this.onDelta,
    required this.onEnd,
    required this.onReset,
  }) : _grip = null;

  const ResizeDivider._held({
    super.key,
    required this.axis,
    required this.label,
    required this.value,
    required this.increasedValue,
    required this.decreasedValue,
    required this.growsTowardEnd,
    required this.step,
    required this.onDelta,
    required this.onEnd,
    required this.onReset,
    required this._grip,
  });

  final _Grip? _grip;

  final Axis axis;

  /// What a screen reader calls it; [ShellWords.resize] when null.
  final String? label;

  /// The size it stands for, for a screen reader.
  final String? value;

  /// What [value] becomes after a screen reader's increase and decrease; [value] when null.
  final String? increasedValue, decreasedValue;

  /// Whether the size it stands for grows as the bar moves toward the end; false for the pane after
  /// the bar. A screen reader's increase makes that size larger either way.
  final bool growsTowardEnd;

  /// How far an arrow key, or a screen reader's increase, moves the bar; four times as far with Shift.
  final double step;

  /// The bar moved by this many logical pixels.
  final ValueChanged<double> onDelta;

  /// A drag or a key press finished: the size is worth keeping.
  final VoidCallback onEnd;

  /// Home or a double click: back to the default size.
  final VoidCallback onReset;

  @override
  State<ResizeDivider> createState() => _ResizeDividerState();
}

class _ResizeDividerState extends State<ResizeDivider> {
  bool _hover = false, _focus = false, _drag = false;
  final _node = FocusNode(debugLabel: 'divider');

  @override
  void initState() {
    super.initState();
    widget._grip?.bar = this;
  }

  @override
  void didUpdateWidget(ResizeDivider old) {
    super.didUpdateWidget(old);
    widget._grip?.bar = this;
  }

  @override
  void dispose() {
    final grip = widget._grip;
    if (identical(grip?.bar, this)) grip!.bar = null;
    _node.dispose();
    super.dispose();
  }

  bool get _horizontal => widget.axis == Axis.horizontal;

  double get _width => widget._grip == null ? _thickness : _hold;

  /// 1 where toward the end of the axis is toward positive coordinates.
  double get _sign =>
      _horizontal && Directionality.of(context) == TextDirection.rtl ? -1 : 1;

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    if (key == LogicalKeyboardKey.home) {
      widget.onReset();
      return KeyEventResult.handled;
    }
    final toward = _horizontal
        ? (_sign > 0
              ? LogicalKeyboardKey.arrowRight
              : LogicalKeyboardKey.arrowLeft)
        : LogicalKeyboardKey.arrowDown;
    final away = _horizontal
        ? (_sign > 0
              ? LogicalKeyboardKey.arrowLeft
              : LogicalKeyboardKey.arrowRight)
        : LogicalKeyboardKey.arrowUp;
    final step =
        widget.step * (HardwareKeyboard.instance.isShiftPressed ? 4 : 1);
    if (key == toward) {
      widget.onDelta(step);
    } else if (key == away) {
      widget.onDelta(-step);
    } else {
      return KeyEventResult.ignored;
    }
    widget.onEnd();
    return KeyEventResult.handled;
  }

  void _begin() {
    _node.requestFocus();
    setState(() => _drag = true);
  }

  void _move(DragUpdateDetails details) =>
      widget.onDelta(_horizontal ? details.delta.dx * _sign : details.delta.dy);

  void _finish() {
    setState(() => _drag = false);
    widget.onEnd();
  }

  void _adjust(double delta) {
    widget.onDelta(delta);
    widget.onEnd();
  }

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    final tokens = LookTokens.of(context);
    final active = _hover || _focus || _drag;
    final width = active ? 3.0 : 1.0;
    final line = Stack(
      alignment: Alignment.center,
      children: [
        SizedBox(
          width: _horizontal ? width : double.infinity,
          height: _horizontal ? double.infinity : width,
          child: ColoredBox(color: active ? tokens.accent : tokens.border),
        ),
        // The line parts two panes; the mark says that it moves, which no pointer hovers to learn on a
        // touch screen.
        SizedBox(
          width: _horizontal ? _markWidth : _markLength,
          height: _horizontal ? _markLength : _markWidth,
          child: DecoratedBox(
            decoration: BoxDecoration(
              color: active
                  ? tokens.accent
                  : Theme.of(context).colorScheme.outline,
              borderRadius: BorderRadius.circular(_markWidth / 2),
            ),
          ),
        ),
      ],
    );
    return Semantics(
      container: true,
      slider: true,
      label: widget.label ?? words.resize,
      value: widget.value,
      increasedValue: widget.value == null
          ? null
          : widget.increasedValue ?? widget.value,
      decreasedValue: widget.value == null
          ? null
          : widget.decreasedValue ?? widget.value,
      hint: words.resizeHint,
      onIncrease: () =>
          _adjust(widget.growsTowardEnd ? widget.step : -widget.step),
      onDecrease: () =>
          _adjust(widget.growsTowardEnd ? -widget.step : widget.step),
      child: Focus(
        focusNode: _node,
        // Arrows alone would come to it and move it, and never go past.
        canRequestFocus: !byArrows(context),
        onKeyEvent: _key,
        onFocusChange: (focus) => setState(() => _focus = focus),
        child: MouseRegion(
          cursor: _horizontal
              ? SystemMouseCursors.resizeColumn
              : SystemMouseCursors.resizeRow,
          onEnter: (_) => setState(() => _hover = true),
          onExit: (_) => setState(() => _hover = false),
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            dragStartBehavior: DragStartBehavior.down,
            onTapDown: (_) => _node.requestFocus(),
            onDoubleTap: () {
              _node.requestFocus();
              widget.onReset();
            },
            onHorizontalDragStart: _horizontal ? (_) => _begin() : null,
            onHorizontalDragUpdate: _horizontal ? _move : null,
            onHorizontalDragEnd: _horizontal ? (_) => _finish() : null,
            onVerticalDragStart: _horizontal ? null : (_) => _begin(),
            onVerticalDragUpdate: _horizontal ? null : _move,
            onVerticalDragEnd: _horizontal ? null : (_) => _finish(),
            child: SizedBox(
              width: _horizontal ? _width : null,
              height: _horizontal ? null : _width,
              child: line,
            ),
          ),
        ),
      ),
    );
  }
}

/// Which pane of a [SplitPane] has the size the person changes.
enum SplitPart { first, second }

/// Two panes along [axis] with a [ResizeDivider] between them. One pane, [sized], has a size the
/// person changes; the other takes the rest. Panes may hold other split panes.
///
/// The sized pane stays within [minSize] and [maxSize] and leaves [otherMin] to the other pane.
/// When the room is smaller than both minimums, the sized pane gives way, then the other one, so
/// nothing overflows. [size] is the size to start with and the one an app gives afterwards.
/// Needs a bounded extent along [axis].
class SplitPane extends StatefulWidget {
  const SplitPane({
    super.key,
    required this.first,
    required this.second,
    this.axis = Axis.horizontal,
    this.sized = SplitPart.first,
    required this.size,
    this.defaultSize,
    this.minSize = 120,
    this.maxSize = double.infinity,
    this.otherMin = 120,
    this.onChanged,
    this.onEnd,
    this.onReset,
    this.label,
    this.step = _step,
    this.dividerKey,
  });

  final Widget first, second;
  final Axis axis;

  /// The pane that has [size].
  final SplitPart sized;

  /// The sized pane's size, in logical pixels, before it is held within its limits.
  final double size;

  /// The size Home and a double click return to; [size] as first built when null.
  final double? defaultSize;

  final double minSize, maxSize;

  /// The least room the other pane keeps.
  final double otherMin;

  /// The person changed the size (every step of a drag).
  final ValueChanged<double>? onChanged;

  /// A drag, a key press or a reset finished: the size is worth keeping.
  final ValueChanged<double>? onEnd;

  /// Home or a double click, told in place of [onChanged] and [onEnd]: for an owner that forgets the size
  /// and goes back to its default itself.
  final VoidCallback? onReset;

  /// What a screen reader calls the divider; [ShellWords.resize] when null.
  final String? label;

  /// How far an arrow key moves the divider; four times as far with Shift.
  final double step;

  /// The key of its [ResizeDivider].
  final Key? dividerKey;

  @override
  State<SplitPane> createState() => _SplitPaneState();
}

class _SplitPaneState extends State<SplitPane> {
  late double _size = widget.size;
  late final double _initial;
  double _available = double.infinity;

  /// Where the drag under way has asked the size to be, past the limits too: the bar stays at the pointer.
  double? _asked;

  final _grip = _Grip();

  @override
  void initState() {
    super.initState();
    _initial = widget.size;
  }

  @override
  void didUpdateWidget(SplitPane old) {
    super.didUpdateWidget(old);
    if (old.size != widget.size) _size = widget.size;
  }

  double _held(double size, double available) {
    var high = math.min(widget.maxSize, available - widget.otherMin);
    high = math.max(0, high);
    final low = math.min(widget.minSize, high);
    return size.clamp(low, high);
  }

  double get _current => _held(_size, _available);

  void _delta(double delta) {
    final sign = widget.sized == SplitPart.first ? 1 : -1;
    final asked = _asked = (_asked ?? _current) + sign * delta;
    setState(() => _size = _held(asked, _available));
    widget.onChanged?.call(_size);
  }

  void _end() {
    _asked = null;
    widget.onEnd?.call(_current);
  }

  void _reset() {
    _asked = null;
    setState(() => _size = widget.defaultSize ?? _initial);
    if (widget.onReset case final reset?) return reset();
    widget.onChanged?.call(_current);
    _end();
  }

  @override
  Widget build(BuildContext context) {
    final words = ShellWords.of(context);
    return LayoutBuilder(
      builder: (context, box) {
        final horizontal = widget.axis == Axis.horizontal;
        _available = (horizontal ? box.maxWidth : box.maxHeight) - splitLine;
        final size = _current;
        final divider = ResizeDivider._held(
          grip: _grip,
          key: widget.dividerKey,
          axis: widget.axis,
          label: widget.label,
          value: words.pixels(size.round()),
          increasedValue: words.pixels(
            _held(size + widget.step, _available).round(),
          ),
          decreasedValue: words.pixels(
            _held(size - widget.step, _available).round(),
          ),
          growsTowardEnd: widget.sized == SplitPart.first,
          step: widget.step,
          onDelta: _delta,
          onEnd: _end,
          onReset: _reset,
        );
        Widget fixed(Widget child) => SizedBox(
          width: horizontal ? size : null,
          height: horizontal ? null : size,
          child: child,
        );
        final first = widget.sized == SplitPart.first
            ? fixed(widget.first)
            : Expanded(child: widget.first);
        final second = widget.sized == SplitPart.second
            ? fixed(widget.second)
            : Expanded(child: widget.second);
        final fromStart = widget.sized == SplitPart.first;
        // Over both panes, its middle on the line between them.
        Widget over(double width, Widget child) {
          final edge = size - (width - splitLine) / 2;
          return PositionedDirectional(
            start: horizontal ? (fromStart ? edge : null) : 0,
            end: horizontal ? (fromStart ? null : edge) : 0,
            top: horizontal ? 0 : (fromStart ? edge : null),
            bottom: horizontal ? 0 : (fromStart ? null : edge),
            width: horizontal ? width : null,
            height: horizontal ? null : width,
            child: child,
          );
        }

        return Stack(
          fit: StackFit.passthrough,
          children: [
            Flex(
              direction: widget.axis,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                first,
                SizedBox(
                  width: horizontal ? splitLine : null,
                  height: horizontal ? null : splitLine,
                ),
                second,
              ],
            ),
            over(_hold, divider),
            over(_touch, _TouchGrip(grip: _grip, horizontal: horizontal)),
          ],
        );
      },
    );
  }
}

/// Takes a finger's drag along the axis beside the bar and lets everything else through to the panes: a tap, a
/// scroll the other way, and a mouse, which has the bar itself.
class _TouchGrip extends StatelessWidget {
  const _TouchGrip({required this.grip, required this.horizontal});

  final _Grip grip;
  final bool horizontal;

  @override
  Widget build(BuildContext context) {
    void begin(DragStartDetails _) => grip.bar?._begin();
    void move(DragUpdateDetails details) => grip.bar?._move(details);
    void end(DragEndDetails _) => grip.bar?._finish();
    return GestureDetector(
      behavior: HitTestBehavior.translucent,
      excludeFromSemantics: true,
      supportedDevices: const {
        PointerDeviceKind.touch,
        PointerDeviceKind.stylus,
        PointerDeviceKind.invertedStylus,
      },
      dragStartBehavior: DragStartBehavior.down,
      onHorizontalDragStart: horizontal ? begin : null,
      onHorizontalDragUpdate: horizontal ? move : null,
      onHorizontalDragEnd: horizontal ? end : null,
      onVerticalDragStart: horizontal ? null : begin,
      onVerticalDragUpdate: horizontal ? null : move,
      onVerticalDragEnd: horizontal ? null : end,
    );
  }
}
