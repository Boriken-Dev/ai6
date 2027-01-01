import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import '../shell/arrow_keys.dart';
import '../shell/focus_mark.dart';
import '../shell/focus_ring.dart';
import '../text_marks.dart';
import 'plot_axis.dart';
import 'plot_layout.dart';
import 'plot_region.dart';
import 'plot_window.dart';
import 'plot_words.dart';
import 'series_painters.dart';
import 'series_shape.dart';

/// A part of a [SeriesPlot]'s axis, in the axis' own values: [start] is the end nearer the axis' first.
typedef PlotRange = ({double start, double end});

/// One series of numbers evenly apart, as a line or an area, with a position on it and a range of its axis that the person
/// brushes and adjusts: a waveform to scrub, a curve of loudness, a clip to trim, a loop to choose.
///
/// [SeriesPlot.band] is the room between two such series, a waveform's least and greatest sample or a value and its spread.
/// Where there are more points than pixels each pixel shows the least and the greatest of its own, so a peak is never lost.
/// Range and position are the app's: it is told of a change and gives the new one back, as with a `Slider`. With no bounded
/// size it is 640 by 240.
class SeriesPlot extends StatefulWidget {
  const SeriesPlot({
    super.key,
    required this.label,
    required this.values,
    required this.axis,
    required this.valueAxis,
    this.area = false,
    this.range,
    this.onRangeChanged,
    this.onRangeSettled,
    this.position,
    this.onPosition,
    this.direction = TextDirection.ltr,
  }) : high = null;

  /// The room between [low] and [high], filled, with a line along each edge.
  ///
  /// The two lists are the same length. A point is missing where either value is NaN, and one whose low is above its high is
  /// drawn the right way round. The scale is of both series, rounded outward, and does not force 0 into it. Range, position,
  /// zoom and keys are a [SeriesPlot]'s.
  const SeriesPlot.band({
    super.key,
    required this.label,
    required List<double> low,
    required List<double> high,
    required this.axis,
    required this.valueAxis,
    this.range,
    this.onRangeChanged,
    this.onRangeSettled,
    this.position,
    this.onPosition,
    this.direction = TextDirection.ltr,
  }) : values = low,
       high = high,
       area = false,
       assert(
         low.length == high.length,
         'a band has a low and a high for each point',
       );

  /// What it shows, for a screen reader.
  final String label;

  /// The points, evenly apart. NaN is a missing one, where the line stops. For a band this is the low edge.
  ///
  /// A `Float32List` or a `Float64List` holds many. Another list object is new data; one changed in place is not looked at again, and
  /// a `sublistView` of it is another object without a copy.
  final List<double> values;

  /// The other edge of a [SeriesPlot.band]; null for a series. Another list object is new data, as for [values].
  final List<double>? high;

  /// What the first and the last point stand for, as 0 and the length of a recording.
  final PlotAxis axis;

  /// The values at the bottom and the top. An infinite value lies at the end it is past.
  final PlotAxis valueAxis;

  /// Whether the room between the line and 0, or the end of the scale nearest to 0, is filled.
  final bool area;

  final PlotRange? range;

  /// The range as a drag or a key makes it, at each step. When null the range is only shown.
  final ValueChanged<PlotRange>? onRangeChanged;

  /// The range as it is when a drag ends, and after each key.
  final ValueChanged<PlotRange>? onRangeSettled;

  /// A place on the axis that is marked, as the one that plays.
  final double? position;

  /// A press, a key, or where [onRangeChanged] is null a drag, asked for another position. When null the plot keeps a place of
  /// its own for the readout.
  final ValueChanged<double>? onPosition;

  /// Which way the axis goes. Time is read from left to right in every language, so it does not follow the text's.
  final TextDirection direction;

  @override
  State<SeriesPlot> createState() => _SeriesPlotState();
}

enum _Handle { start, end }

enum _Drag { handle, brush, position, pan }

class _SeriesPlotState extends State<SeriesPlot> implements PlotPointers {
  /// How wide a pointer takes hold of a handle, and half of it, which the plot leaves at its sides.
  static const double _grip = 24, _side = _grip / 2;

  final _place = FocusNode(debugLabel: 'series position');
  final _handles = {
    for (final each in _Handle.values) each: FocusNode(debugLabel: each.name),
  };

  late SeriesSummary _summary;

  /// The lists the summary was made from. A new object for either is new data.
  List<double>? _seen, _seenHigh;

  late PlotScale _axis;
  PlotWindow _window = const PlotWindow();
  Size _plot = Size.zero;

  /// The place that is read out where the app keeps none.
  double? _own;
  Offset? _pointer;

  /// Whether the pointer moved last, and not the keyboard.
  bool _pointing = false;

  _Drag? _drag;
  _Handle _held = _Handle.start;

  /// From the pointer to the handle it holds, or where it last was in a pan, and where a brush began.
  double _grab = 0, _anchor = 0;

  /// The range last told and not yet settled.
  PlotRange? _told;

  Object? _shapeOf;
  late SeriesShape _shape;

  int get _count => widget.values.length;
  bool get _mirrored => widget.direction == TextDirection.rtl;
  bool get _adjusts => widget.onRangeChanged != null && _count > 0;

  /// The app's range within the axis and in its order; null for none.
  PlotRange? get _range {
    final range = widget.range;
    if (range == null || range.start.isNaN || range.end.isNaN) return null;
    final start = _axis.clamp(range.start), end = _axis.clamp(range.end);
    return _axis.fraction(start) <= _axis.fraction(end)
        ? (start: start, end: end)
        : (start: end, end: start);
  }

  double get _at {
    final kept = widget.onPosition == null ? _own : widget.position ?? _own;
    return kept == null || kept.isNaN
        ? _axis.at(_window.from)
        : _axis.clamp(kept);
  }

  @override
  void initState() {
    super.initState();
    _measure();
    _axis = PlotScale.of(widget.axis, _count);
    for (final node in [_place, ..._handles.values]) {
      node.addListener(() => _focusChanged(node));
    }
  }

  @override
  void didUpdateWidget(SeriesPlot old) {
    super.didUpdateWidget(old);
    _measure();
    _axis = PlotScale.of(widget.axis, _count);
  }

  /// Makes the summary again when either list is a new object. A band is the two edges as one series.
  void _measure() {
    final high = widget.high;
    if (identical(_seen, widget.values) && identical(_seenHigh, high)) return;
    if (_seen != null && _seen!.length != _count) _window = const PlotWindow();
    _seen = widget.values;
    _seenHigh = high;
    _summary = high == null
        ? SeriesSummary(widget.values)
        : SeriesSummary(BandSamples(widget.values, high));
  }

  @override
  void dispose() {
    _place.dispose();
    for (final node in _handles.values) {
      node.dispose();
    }
    super.dispose();
  }

  void _focusChanged(FocusNode node) => setState(() {
    if (!node.hasFocus || _drag != null) return;
    ArrowKeys.of(context)?.letGo(node);
    if (!focusMarked) return;
    if (!identical(node, _place)) {
      _show(_valueOf(_handleOf(node)));
    } else if (!_pointing) {
      _own ??= _at;
      _show(_at);
    }
  });

  _Handle _handleOf(FocusNode node) =>
      identical(node, _handles[_Handle.start]) ? _Handle.start : _Handle.end;

  double _valueOf(_Handle handle) {
    final range = _range;
    if (range == null) return _axis.first;
    return handle == _Handle.start ? range.start : range.end;
  }

  /// Pans until [value] is in view, a little inside.
  void _show(double value) {
    final at = _axis.fraction(value), room = _window.span * 0.05;
    final view = _window.toView(at);
    if (view >= 0 && view <= 1) return;
    _window = _window.showing(at - room, at + room);
  }

  // Places.

  double _flip(double x) => _mirrored ? _plot.width - x : x;
  double _xOf(double value) =>
      _flip(_window.toView(_axis.fraction(value)) * _plot.width);

  /// The axis' value at [x], within its ends however far past them that is.
  double _valueAt(double x) => _plot.width <= 0
      ? _axis.first
      : _axis.at(_window.toWhole(_flip(x) / _plot.width).clamp(0.0, 1.0));

  /// Where a pointer takes hold of each handle; null where it is out of view. Near each other they go apart, so that both can be
  /// taken.
  Rect? _targetOf(_Handle handle) {
    final range = _range;
    if (range == null) return null;
    final start = _xOf(range.start), end = _xOf(range.end);
    final inner = math.min(_side, (end - start).abs() / 2);
    final own = handle == _Handle.start ? start : end;
    if (own < -0.5 || own > _plot.width + 0.5) return null;
    final onLeft = (handle == _Handle.start) != _mirrored;
    return Rect.fromLTWH(
      onLeft ? own + inner - _grip : own - inner,
      0,
      _grip,
      _plot.height,
    );
  }

  _Handle? _handleAt(Offset at) {
    if (!_adjusts) return null;
    for (final handle in _Handle.values) {
      if (_targetOf(handle)?.contains(at) ?? false) return handle;
    }
    return null;
  }

  // The range.

  void _tell(PlotRange range) {
    if (range == (_told ?? _range)) return;
    _told = range;
    widget.onRangeChanged?.call(range);
  }

  void _settle() {
    final range = _told;
    _told = null;
    if (range != null) widget.onRangeSettled?.call(range);
  }

  /// The range with one end at [value], held at the other end: handles do not cross.
  PlotRange _with(_Handle handle, double value) {
    final range = _range!;
    final other = handle == _Handle.start ? range.end : range.start;
    final past = handle == _Handle.start
        ? _axis.fraction(value) > _axis.fraction(other)
        : _axis.fraction(value) < _axis.fraction(other);
    final to = past ? other : value;
    return handle == _Handle.start
        ? (start: to, end: range.end)
        : (start: range.start, end: to);
  }

  // The pointers. The region is wider than the plot, by half a grip on each side.

  Offset _inPlot(Offset at) => at.translate(-_side, 0);

  _Drag _dragFrom(Offset at) {
    if (_handleAt(at) != null) return _Drag.handle;
    if (_adjusts) return _Drag.brush;
    return widget.onPosition != null ? _Drag.position : _Drag.pan;
  }

  @override
  bool claims(Offset from, Offset by, {required bool trackpad}) {
    if (by.dx.abs() <= by.dy.abs() || _count == 0) return false;
    final pans = trackpad || _dragFrom(_inPlot(from)) == _Drag.pan;
    return !pans || _window.canPan(_across(-by.dx));
  }

  /// A distance on the screen as a part of the axis.
  double _across(double by) => _plot.width <= 0
      ? 0
      : by / _plot.width * _window.span * (_mirrored ? -1 : 1);

  @override
  void dragStart(Offset from) {
    final at = _inPlot(from);
    final drag = _dragFrom(at);
    _told = null;
    setState(() => _drag = drag);
    switch (drag) {
      case _Drag.handle:
        _held = _handleAt(at)!;
        _grab = at.dx - _xOf(_valueOf(_held));
        _handles[_held]!.requestFocus();
      case _Drag.brush:
        _anchor = _valueAt(at.dx);
      case _Drag.position:
        _place.requestFocus();
      case _Drag.pan:
        _grab = at.dx;
    }
  }

  @override
  void dragTo(Offset at) {
    final x = _inPlot(at).dx;
    if (_pointer != null) setState(() => _pointer = _inPlot(at));
    switch (_drag) {
      case _Drag.handle:
        if (_range != null) _tell(_with(_held, _valueAt(x - _grab)));
      case _Drag.brush:
        final value = _valueAt(x);
        _tell(
          _axis.fraction(value) < _axis.fraction(_anchor)
              ? (start: value, end: _anchor)
              : (start: _anchor, end: value),
        );
      case _Drag.position:
        _moveTo(_valueAt(x));
      case _Drag.pan:
        setState(() => _window = _window.panned(_across(_grab - x)));
        _grab = x;
      case null:
    }
  }

  @override
  void dragEnd() {
    setState(() => _drag = null);
    _settle();
  }

  PlotWindow _zoomed(double x, double scale) => _plot.width <= 0
      ? _window
      : _window.zoomed(
          scale,
          (_flip(x) / _plot.width).clamp(0.0, 1.0),
          4 / math.max(1, _count - 1),
        );

  @override
  void transform(Offset at, Offset by, double scale) => setState(() {
    if (_pointer != null) _pointer = _inPlot(at);
    _window = _zoomed(_inPlot(at).dx, scale);
    _window = _window.panned(_across(-by.dx));
  });

  @override
  void tap(Offset at) {
    if (_count == 0) return;
    final place = _inPlot(at);
    if (_handleAt(place) case final handle?) {
      return _handles[handle]!.requestFocus();
    }
    _place.requestFocus();
    _moveTo(_valueAt(place.dx));
  }

  @override
  void hover(Offset? at) {
    if (at == null && _pointer == null) return;
    setState(() {
      _pointer = at == null ? null : _inPlot(at);
      _pointing = at != null;
    });
  }

  @override
  VoidCallback? wheelPan(Offset at, Offset by) {
    final to = _across(by.dx);
    if (!_window.canPan(to)) return null;
    return () => setState(() => _window = _window.panned(to));
  }

  @override
  VoidCallback? wheelZoom(Offset at, double scale) {
    final to = _zoomed(_inPlot(at).dx, scale);
    return to == _window ? null : () => setState(() => _window = to);
  }

  // The keyboard and a screen reader.

  void _moveTo(double value) {
    setState(() => _own = value);
    widget.onPosition?.call(value);
  }

  /// The next multiple of a round step from [value], toward the axis' last or its first: a hundredth of what is in view, or the
  /// next point where that is further.
  double _stepped(double value, bool forward, {double times = 1}) {
    final whole = (_axis.last / 2 - _axis.first / 2).abs() * 2;
    final between = _count < 2 ? 0.0 : whole / (_count - 1);
    final round = niceStep(whole * _window.span / 100);
    final points = between > round;
    final step = (points ? between : round) * times;
    if (step <= 0 || !step.isFinite) return forward ? _axis.last : _axis.first;
    final from = points ? _axis.first : 0.0;
    final up = forward == (_axis.first <= _axis.last);
    final now = (value - from) / step;
    final to = up ? (now + 1e-6).floor() + 1 : (now - 1e-6).ceil() - 1;
    return _axis.clamp(
      // Dividing by a whole number keeps 3 tenths 0.3.
      !points && step < 1 ? to / (1 / step).roundToDouble() : from + to * step,
    );
  }

  double _valueFor(FocusNode node) =>
      identical(node, _place) ? _at : _valueOf(_handleOf(node));

  void _set(FocusNode node, double value) {
    final place = identical(node, _place);
    if (!place && _range == null) return;
    final range = place ? null : _with(_handleOf(node), value);
    setState(() {
      _pointing = false;
      _show(
        range == null
            ? value
            : _handleOf(node) == _Handle.start
            ? range.start
            : range.end,
      );
    });
    if (range == null) return _moveTo(value);
    _tell(range);
    _settle();
  }

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (event is KeyUpEvent || _count == 0) return KeyEventResult.ignored;
    if (ArrowKeys.of(context)?.keyAt(node, event) case final result?) {
      setState(() {});
      return result;
    }
    final keys = HardwareKeyboard.instance;
    if (keys.isAltPressed || keys.isControlPressed || keys.isMetaPressed) {
      return KeyEventResult.ignored;
    }
    final value = _valueFor(node);
    final times = keys.isShiftPressed ? 10.0 : 1.0;
    switch (event.logicalKey) {
      case LogicalKeyboardKey.arrowRight:
        _set(node, _stepped(value, !_mirrored, times: times));
      case LogicalKeyboardKey.arrowLeft:
        _set(node, _stepped(value, _mirrored, times: times));
      case LogicalKeyboardKey.home:
        _set(node, _axis.first);
      case LogicalKeyboardKey.end:
        _set(node, _axis.last);
      default:
        final scale = zoomOf(event);
        if (scale == null) return KeyEventResult.ignored;
        setState(() {
          _show(value);
          _window = _zoomed(_xOf(value), scale);
        });
    }
    return KeyEventResult.handled;
  }

  // What is said.

  SeriesBins get _bins => SeriesBins(_count, _window, _plot.width);

  /// The place that is read at [value], and what is there: the point nearest, or the least and the greatest of those that share
  /// its pixel.
  ({double at, ({double low, double high})? span}) _read(double value) {
    if (_count == 0 || _plot.width <= 0) return (at: value, span: null);
    final bins = _bins;
    final (from, to) = bins.at(_axis.fraction(value));
    final (start, end) = widget.high == null
        ? (from, to)
        : BandSamples.span(from, to);
    return (
      at: bins.binned || _count == 1 ? value : _axis.at(from / (_count - 1)),
      span: _summary.between(start, end),
    );
  }

  /// [exact] says [value] itself and not the point's place, where the position is the app's.
  String _said(double value, PlotWords words, {bool exact = false}) {
    final (:at, :span) = _read(value);
    final format = widget.valueAxis.format;
    final String what;
    if (span == null) {
      what = words.missing;
    } else {
      final low = format(span.low), high = format(span.high);
      what = low == high ? low : words.between(low, high);
    }
    return words.point(widget.axis.format(exact ? value : at), what);
  }

  PlotScale get _values {
    final scale = PlotScale.values(widget.valueAxis, _summary.finite);
    var low = scale.first, high = scale.last;
    // An area is read from 0.
    if (widget.area && widget.valueAxis.first == null) low = math.min(low, 0);
    if (widget.area && widget.valueAxis.last == null) high = math.max(high, 0);
    if (low == high) {
      final room = math.max(1.0, low.abs() * 0.1);
      const most = double.maxFinite;
      low = (low - room).clamp(-most, most);
      high = (high + room).clamp(-most, most);
    }
    // Ends of the data's are rounded outward, so that they have labels and the curve does not lie on them.
    final step = niceStep(high / 3 - low / 3);
    if (step > 0) {
      final under = (low / step + 1e-9).floorToDouble() * step;
      final over = (high / step - 1e-9).ceilToDouble() * step;
      if (widget.valueAxis.first == null && under.isFinite) low = under;
      if (widget.valueAxis.last == null && over.isFinite) high = over;
    }
    return PlotScale(widget.valueAxis, low, high);
  }

  SeriesShape _shapeFor(PlotScale values) {
    final height = _plot.height;
    final key = (
      _summary,
      _bins,
      height,
      values.first,
      values.last,
      _mirrored,
      widget.area,
    );
    if (key == _shapeOf) return _shape;
    _shapeOf = key;
    double y(double value) => _yOf(value, values).clamp(-1e5, 1e5);
    return _shape = SeriesShape(
      _summary,
      _bins,
      mirrored: _mirrored,
      y: y,
      base: widget.area ? y(values.clamp(0)) : null,
    );
  }

  /// Where a value lies in the plot, whose edges are half a line inside so that the line there is whole.
  double _yOf(double value, PlotScale values) {
    final up = value.isInfinite
        ? ((value > 0) == (values.first <= values.last) ? 1 : 0)
        : values.fraction(value);
    return (1 - up) * (_plot.height - 2) + 1;
  }

  @override
  Widget build(BuildContext context) => NotSelectable(child: _built(context));

  Widget _built(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final size = plotSize(box);
      final look = LookTokens.of(context);
      final words = PlotWords.of(context);
      final values = _values;
      final layout = _layout(context, size, values);
      _plot = layout.plot.size;

      final range = _range;
      final dragged = _drag == _Drag.handle || _drag == _Drag.brush;
      final pointer = _pointer;
      final hovered =
          _pointing &&
              !dragged &&
              _count > 0 &&
              pointer != null &&
              (Offset.zero & _plot).contains(pointer)
          ? _valueAt(pointer.dx)
          : null;
      final rests = ArrowKeys.of(context)?.restsAt(_place) ?? false;
      final read =
          hovered ?? (_place.hasFocus && !rests && _count > 0 ? _at : null);
      final said = read != null
          ? _said(read, words)
          : range != null
          ? words.between(
              widget.axis.format(range.start),
              widget.axis.format(range.end),
            )
          : '';
      final over = pointer == null ? null : _handleAt(pointer);
      final position = widget.position;
      final region = PlotRegion(
        pointers: this,
        cursor: _drag == _Drag.handle || over != null
            ? SystemMouseCursors.resizeColumn
            : MouseCursor.defer,
        child: Stack(
          children: [
            Positioned.fill(
              left: _side,
              right: _side,
              child: _position(
                words,
                RepaintBoundary(
                  child: CustomPaint(
                    painter: CurvePainter(
                      shape: _shapeFor(values),
                      look: look,
                      range: range == null
                          ? null
                          : (_xOf(range.start), _xOf(range.end)),
                    ),
                  ),
                ),
              ),
            ),
            Positioned.fill(
              child: IgnorePointer(
                child: CustomPaint(
                  painter: MarksPainter(
                    look: look,
                    side: _side,
                    read: read == null ? null : _dotOf(read, values),
                    position: position == null || position.isNaN || _count == 0
                        ? null
                        : _xOf(_axis.clamp(position)),
                    handles: [
                      if (_adjusts && range != null)
                        for (final each in _Handle.values)
                          (
                            x: _xOf(_valueOf(each)),
                            active: each == over || _handles[each]!.hasFocus,
                          ),
                    ],
                  ),
                ),
              ),
            ),
            if (_adjusts && range != null)
              for (final each in _Handle.values) _handle(each, words),
          ],
        ),
      );
      return SizedBox.fromSize(
        size: size,
        child: Semantics(
          container: true,
          explicitChildNodes: true,
          label: widget.label,
          child: FocusTraversalGroup(
            policy: WidgetOrderTraversalPolicy(),
            child: Stack(
              children: [
                Positioned.fill(
                  child: RepaintBoundary(
                    child: CustomPaint(
                      painter: AxesPainter(
                        layout,
                        look,
                        lines: true,
                        side: _side,
                      ),
                    ),
                  ),
                ),
                Positioned.fromRect(
                  rect: Rect.fromLTRB(
                    layout.plot.left - _side,
                    layout.plot.top,
                    layout.plot.right + _side,
                    layout.plot.bottom,
                  ),
                  child: region,
                ),
                if (layout.footer case final footer?)
                  Positioned.fromRect(
                    rect: footer,
                    child: PlotReadout(said, live: hovered != null),
                  ),
              ],
            ),
          ),
        ),
      );
    },
  );

  PlotLayout _layout(BuildContext context, Size size, PlotScale values) {
    final text = PlotReadout.labels(context);
    // With no numbers and no scale of the app's there is nothing to label.
    final scaled =
        _summary.finite != null ||
        widget.valueAxis.first != null && widget.valueAxis.last != null;
    bool within(double view) => view > -1e-6 && view < 1 + 1e-6;
    return PlotLayout(
      size: size,
      text: text,
      lineHeight: PlotReadout.heightOf(context),
      lines: 1,
      mirrored: _mirrored,
      top: text.size('0').height / 2,
      side: _side,
      vertical: (extent, most) => [
        if (scaled)
          for (final tick in values.ticks(0, 1, most))
            if (values.fraction(tick.at) case final up when within(up))
              (at: (1 - up) * extent, label: tick.label),
      ],
      horizontal: (extent, most) => [
        if (_count > 0)
          for (final tick in _axis.ticks(
            _window.from,
            _window.from + _window.span,
            most,
          ))
            if (_window.toView(_axis.fraction(tick.at)) case final view
                when within(view))
              (at: (_mirrored ? 1 - view : view) * extent, label: tick.label),
      ],
    );
  }

  /// Where the readout's line stands, and its point where one is drawn by itself.
  ({double x, double? y}) _dotOf(double value, PlotScale values) {
    final (:at, :span) = _read(value);
    return (
      x: _xOf(at),
      // One dot cannot say two values. A series' point has the same value twice.
      y: _bins.binned || span == null || span.low != span.high
          ? null
          : _yOf(span.low, values),
    );
  }

  Widget _slider({
    required FocusNode node,
    required String label,
    required String hint,
    required String Function(double value) say,
    required double radius,
    required Widget child,
  }) {
    final value = _valueFor(node);
    double next(bool forward) {
      final to = _stepped(value, forward);
      if (identical(node, _place) || _range == null) return to;
      final range = _with(_handleOf(node), to);
      return _handleOf(node) == _Handle.start ? range.start : range.end;
    }

    return Semantics(
      container: true,
      slider: true,
      label: label,
      hint: hint,
      value: say(value),
      increasedValue: say(next(true)),
      decreasedValue: say(next(false)),
      onIncrease: () => _set(node, next(true)),
      onDecrease: () => _set(node, next(false)),
      child: FocusRing(
        radius: BorderRadius.circular(radius),
        child: ControlFocus(focusNode: node, onKeyEvent: _key, child: child),
      ),
    );
  }

  Widget _position(PlotWords words, Widget child) => _count == 0
      ? child
      : _slider(
          node: _place,
          label: words.position,
          hint: words.seriesHint,
          say: (value) => _said(value, words, exact: widget.onPosition != null),
          radius: 2,
          child: child,
        );

  /// A handle as the keyboard and a screen reader find it; the pointer's part is the region's.
  Widget _handle(_Handle handle, PlotWords words) {
    // One out of view stays at the plot's edge, and comes into view with the focus.
    final x = _xOf(_valueOf(handle)).clamp(0.0, _plot.width);
    final rect =
        _targetOf(handle) ?? Rect.fromLTWH(x - _side, 0, _grip, _plot.height);
    return Positioned.fromRect(
      key: ValueKey(handle),
      rect: rect.translate(_side, 0),
      child: _slider(
        node: _handles[handle]!,
        label: handle == _Handle.start ? words.rangeStart : words.rangeEnd,
        hint: words.seriesHint,
        say: widget.axis.format,
        radius: 4,
        child: const SizedBox.expand(),
      ),
    );
  }
}
