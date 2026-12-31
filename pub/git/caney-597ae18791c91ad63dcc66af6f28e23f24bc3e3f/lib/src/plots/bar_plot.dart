import 'dart:math' as math;

import 'package:caney_core/text.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import '../appearance/colors.dart';
import '../shell/arrow_keys.dart';
import '../shell/focus_mark.dart';
import '../shell/focus_ring.dart';
import '../text_marks.dart';
import 'bar_shape.dart';
import 'plot_axis.dart';
import 'plot_layout.dart';
import 'plot_ramp.dart' show Lab;
import 'plot_region.dart';
import 'plot_words.dart';

/// One series of a [BarPlot]: a value for each of its labels.
@immutable
class BarSeries {
  const BarSeries({this.name = '', required this.values, this.color});

  /// What the series is, in the legend and the readout; needed where there are several.
  final String name;

  /// A value for each label. NaN, or one that is not finite, is a missing one, which has no bar and is not a zero.
  ///
  /// Another list object is new data; one changed in place is not looked at again.
  final List<double> values;

  /// Its colour; one of the look's accent and hues apart from it when null.
  final Color? color;
}

/// Bars for a list of labelled values, of one series or several, beside each other or stacked, from 0 up and down.
///
/// The value at the pointer, at a touch or at the keyboard's place is told in a line under it, and a screen reader hears one
/// sentence about all of them and a value to adjust. Labels that have no room are left out. With no bounded size it is 640
/// by 240.
class BarPlot extends StatefulWidget {
  const BarPlot({
    super.key,
    required this.label,
    required this.labels,
    required this.series,
    required this.valueAxis,
    this.stacked = false,
    this.direction = TextDirection.ltr,
  });

  /// What it shows, for a screen reader.
  final String label;

  /// What each bar, or group of bars, stands for.
  final List<String> labels;

  final List<BarSeries> series;

  /// How a value is written. The scale always has 0 in it; [PlotAxis.first] and [PlotAxis.last] widen or narrow it, never
  /// past 0.
  final PlotAxis valueAxis;

  /// Whether the series stand on each other, those below 0 hanging under each other.
  final bool stacked;

  /// Which way the labels go: from right to left for a calendar in a language that reads so.
  final TextDirection direction;

  @override
  State<BarPlot> createState() => _BarPlotState();
}

class _BarPlotState extends State<BarPlot> implements PlotPointers {
  final _place = FocusNode(debugLabel: 'bar position');
  late BarData _data;

  /// The label the keyboard or a touch is at.
  int _at = 0;
  Offset? _pointer;

  /// Whether the pointer moved last, and not the keyboard.
  bool _pointing = false;
  bool _dragging = false;
  double _width = 0;

  int get _count => widget.labels.length;
  bool get _mirrored => widget.direction == TextDirection.rtl;
  bool get _empty => _count == 0 || widget.series.isEmpty;

  @override
  void initState() {
    super.initState();
    _read();
    _place.addListener(_focusChanged);
  }

  @override
  void didUpdateWidget(BarPlot old) {
    super.didUpdateWidget(old);
    final same =
        _data.count == _count &&
        _data.stacked == widget.stacked &&
        _data.series.length == widget.series.length &&
        Iterable<int>.generate(widget.series.length)
            .every((i) => identical(_data.series[i], widget.series[i].values));
    if (!same) _read();
  }

  void _read() {
    assert(
      widget.series.every((series) => series.values.length == _count),
      'each series of a BarPlot has a value, or NaN, for each label',
    );
    _data = BarData(_count, [
      for (final series in widget.series) series.values,
    ], stacked: widget.stacked);
    _at = math.max(0, math.min(_at, _count - 1));
  }

  @override
  void dispose() {
    _place.dispose();
    super.dispose();
  }

  void _focusChanged() => setState(() {
    if (!_place.hasFocus || _dragging) return;
    ArrowKeys.of(context)?.letGo(_place);
    if (focusMarked) _pointing = false;
  });

  // The pointers.

  int _indexAt(double x) => _width <= 0
      ? 0
      : ((_mirrored ? _width - x : x) / _width * _count).floor().clamp(
          0,
          _count - 1,
        );

  @override
  bool claims(Offset from, Offset by, {required bool trackpad}) =>
      !trackpad && !_empty && by.dx.abs() > by.dy.abs();

  @override
  void dragStart(Offset from) {
    _dragging = true;
    _place.requestFocus();
    setState(() => _at = _indexAt(from.dx));
  }

  @override
  void dragTo(Offset at) => setState(() {
    _at = _indexAt(at.dx);
    if (_pointer != null) _pointer = at;
  });

  @override
  void dragEnd() => _dragging = false;

  @override
  void transform(Offset at, Offset by, double scale) {}

  @override
  void tap(Offset at) {
    if (_empty) return;
    _place.requestFocus();
    setState(() => _at = _indexAt(at.dx));
  }

  @override
  void hover(Offset? at) {
    if (at == null && _pointer == null) return;
    setState(() {
      _pointer = at;
      _pointing = at != null;
    });
  }

  @override
  VoidCallback? wheelPan(Offset at, Offset by) => null;

  @override
  VoidCallback? wheelZoom(Offset at, double scale) => null;

  // The keyboard and a screen reader.

  void _moveTo(int at) => setState(() {
    _pointing = false;
    _at = at.clamp(0, _count - 1);
  });

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (event is KeyUpEvent || _empty) return KeyEventResult.ignored;
    if (ArrowKeys.of(context)?.keyAt(node, event) case final result?) {
      setState(() => _pointing = false);
      return result;
    }
    final keys = HardwareKeyboard.instance;
    if (keys.isAltPressed || keys.isControlPressed || keys.isMetaPressed) {
      return KeyEventResult.ignored;
    }
    final step = keys.isShiftPressed ? 10 : 1;
    switch (event.logicalKey) {
      case LogicalKeyboardKey.arrowRight:
        _moveTo(_at + (_mirrored ? -step : step));
      case LogicalKeyboardKey.arrowLeft:
        _moveTo(_at + (_mirrored ? step : -step));
      case LogicalKeyboardKey.home:
        _moveTo(0);
      case LogicalKeyboardKey.end:
        _moveTo(_count - 1);
      default:
        return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  // What is said.

  String _write(double value, PlotWords words) =>
      value.isFinite ? widget.valueAxis.format(value) : words.missing;

  String _said(int at, PlotWords words) {
    final parts = <String>[];
    var total = 0.0, present = 0;
    for (final (i, series) in widget.series.indexed) {
      final value = _data.at(i, at);
      if (!value.isNaN) {
        total += value;
        present++;
      }
      final name = oneLine(series.name);
      final what = _write(value, words);
      parts.add(name.isEmpty ? what : words.barsSeries(name, what));
    }
    if (widget.stacked && widget.series.length > 1 && present > 0) {
      parts.add(words.barsTotal(_write(total, words)));
    }
    return words.point(oneLine(widget.labels[at]), parts.join(', '));
  }

  String _summary(PlotWords words) {
    final (least, greatest) = (_data.least, _data.greatest);
    if (least == null || greatest == null) return words.barsNone;
    String place(BarValue found) {
      final series = found.series;
      final name = series == null ? '' : oneLine(widget.series[series].name);
      final label = oneLine(widget.labels[found.label]);
      return words.point(
        name.isEmpty ? label : '$label, $name',
        _write(found.value, words),
      );
    }

    final said = words.barsSummary(_data.values, place(least), place(greatest));
    return _data.missing == 0
        ? said
        : '$said, ${words.barsMissing(_data.missing)}';
  }

  /// The accent, then hues apart from it, each of which is seen on the ground.
  List<Color> _colors(LookTokens look) {
    final first = Lab.of(look.accent);
    final hue = math.atan2(first.b, first.a);
    final away = Lab.of(look.surface).l > .5 ? -1 : 1;
    const turns = [150, 250, 70, 305, 200, 110];
    Color own(int i) {
      if (i == 0) return look.accent;
      final angle = hue + turns[(i - 1) % turns.length] * math.pi / 180;
      final light = (first.l + (i.isOdd ? .12 : -.04) * away).clamp(.2, .9);
      final color = Lab(
        light,
        math.cos(angle) * .13,
        math.sin(angle) * .13,
      ).fitted.color;
      return readable(color, (_) => [look.surface], minimum: 3) ?? look.text;
    }

    return [
      for (final (i, series) in widget.series.indexed) series.color ?? own(i),
    ];
  }

  @override
  Widget build(BuildContext context) => NotSelectable(
    child: LayoutBuilder(builder: (context, box) => _built(context, box)),
  );

  Widget _built(BuildContext context, BoxConstraints box) {
    final size = plotSize(box);
    final look = LookTokens.of(context);
    final words = PlotWords.of(context);
    final colors = _colors(look);
    final text = PlotReadout.labels(context);
    final line = PlotReadout.heightOf(context);
    final legend =
        widget.series.length > 1 && size.height >= 120 && size.width >= 80
        ? line + 4
        : 0.0;
    final scale = barScale(widget.valueAxis, _data);
    final layout = PlotLayout(
      size: Size(size.width, size.height - legend),
      text: text,
      lineHeight: line,
      lines: 1,
      mirrored: _mirrored,
      top: text.size('0').height / 2,
      vertical: (extent, most) => [
        for (final tick in scale.ticks(0, 1, most))
          if (scale.fraction(tick.at) case final up
              when up > -1e-6 && up < 1 + 1e-6)
            (at: (1 - up) * extent, label: tick.label),
      ],
      horizontal: (extent, most) => barLabels(
        widget.labels,
        extent,
        (label) => text.size(label).width,
        mirrored: _mirrored,
      ),
    );
    _width = layout.plot.width;

    final pointer = _pointer;
    final hovered =
        _pointing &&
            !_empty &&
            pointer != null &&
            (Offset.zero & layout.plot.size).contains(pointer)
        ? _indexAt(pointer.dx)
        : null;
    final rests = ArrowKeys.of(context)?.restsAt(_place) ?? false;
    final read = hovered ?? (_place.hasFocus && !rests && !_empty ? _at : null);

    final bars = RepaintBoundary(
      child: CustomPaint(
        painter: BarsPainter(
          data: _data,
          scale: scale,
          colors: colors,
          look: look,
          mirrored: _mirrored,
        ),
      ),
    );
    final region = PlotRegion(
      pointers: this,
      child: Stack(
        children: [
          if (read != null)
            Positioned.fill(
              child: CustomPaint(
                painter: _PlacePainter(
                  look: look,
                  at: _mirrored ? _count - 1 - read : read,
                  count: _count,
                ),
              ),
            ),
          Positioned.fill(
            child: _empty
                ? bars
                : Semantics(
                    container: true,
                    slider: true,
                    label: words.position,
                    hint: words.barsHint,
                    value: _said(_at, words),
                    increasedValue: _said(math.min(_at + 1, _count - 1), words),
                    decreasedValue: _said(math.max(_at - 1, 0), words),
                    onIncrease: () => _moveTo(_at + 1),
                    onDecrease: () => _moveTo(_at - 1),
                    child: FocusRing(
                      radius: BorderRadius.circular(2),
                      child: ControlFocus(
                        focusNode: _place,
                        onKeyEvent: _key,
                        child: bars,
                      ),
                    ),
                  ),
          ),
        ],
      ),
    );

    return SizedBox.fromSize(
      size: size,
      child: Semantics(
        container: true,
        explicitChildNodes: true,
        label: '${widget.label}. ${_summary(words)}',
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (legend > 0)
              SizedBox(height: legend, child: _legend(colors, size.width)),
            Expanded(
              child: Stack(
                children: [
                  Positioned.fill(
                    child: RepaintBoundary(
                      child: CustomPaint(
                        painter: AxesPainter(layout, look, lines: true),
                      ),
                    ),
                  ),
                  Positioned.fromRect(rect: layout.plot, child: region),
                  if (layout.footer case final footer?)
                    Positioned.fromRect(
                      rect: footer,
                      child: PlotReadout(
                        read == null ? '' : _said(read, words),
                        live: hovered != null,
                      ),
                    ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  /// One line of names; those with no room are not shown, and the readout names them all.
  Widget _legend(List<Color> colors, double width) => Wrap(
    clipBehavior: Clip.hardEdge,
    spacing: 12,
    children: [
      for (final (i, series) in widget.series.indexed)
        Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            SizedBox.square(dimension: 10, child: ColoredBox(color: colors[i])),
            const SizedBox(width: 4),
            ConstrainedBox(
              constraints: BoxConstraints(maxWidth: width / 2 - 14),
              child: Text(
                oneLine(series.name),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: PlotReadout.styleOf(context),
              ),
            ),
          ],
        ),
    ],
  );
}

/// The bars, and the line at 0 where some go below it.
class BarsPainter extends CustomPainter {
  BarsPainter({
    required this.data,
    required this.scale,
    required this.colors,
    required this.look,
    required this.mirrored,
  });

  final BarData data;
  final PlotScale scale;
  final List<Color> colors;
  final LookTokens look;
  final bool mirrored;

  @override
  void paint(Canvas canvas, Size size) {
    if (scale.first < 0 && !size.isEmpty) {
      final y = ((1 - scale.fraction(0)) * size.height).floorToDouble() + .5;
      canvas.drawLine(
        Offset(0, y),
        Offset(size.width, y),
        Paint()
          ..color = look.muted
          ..strokeWidth = 1,
      );
    }
    final paint = Paint();
    for (final bar in barsOf(data, scale, size, mirrored: mirrored)) {
      canvas.drawRect(bar.rect, paint..color = colors[bar.series]);
    }
  }

  @override
  bool shouldRepaint(BarsPainter old) =>
      !identical(old.data, data) ||
      old.scale.first != scale.first ||
      old.scale.last != scale.last ||
      !listEquals(old.colors, colors) ||
      old.look != look ||
      old.mirrored != mirrored;
}

/// A band behind the label that is read out.
class _PlacePainter extends CustomPainter {
  _PlacePainter({required this.look, required this.at, required this.count});

  final LookTokens look;
  final int at, count;

  @override
  void paint(Canvas canvas, Size size) {
    final slot = size.width / count;
    final width = math.max(slot, 2.0);
    canvas.drawRect(
      Rect.fromLTWH((at + .5) * slot - width / 2, 0, width, size.height),
      Paint()..color = look.text.withValues(alpha: .1),
    );
  }

  @override
  bool shouldRepaint(_PlacePainter old) =>
      old.look != look || old.at != at || old.count != count;
}
