import 'dart:math' as math;

import 'package:flutter/semantics.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import '../shell/arrow_keys.dart';
import '../shell/focus_ring.dart';
import '../text_marks.dart';
import 'grid_raster.dart';
import 'plot_axis.dart';
import 'plot_layout.dart';
import 'plot_ramp.dart';
import 'plot_region.dart';
import 'plot_window.dart';
import 'plot_words.dart';

/// A dense grid of numbers drawn through a colour ramp: a calendar of days, a map of activity, a spectrogram.
///
/// The cells become an image once, when [values] or the ramp change, and a pan or a zoom draws that image again. A wheel, a drag
/// and a pinch move and enlarge it, and one it has no use for goes on to what is around it. The line under it says the cell
/// that the pointer or the keyboard is at. With no bounded size it is 640 by 240.
class IntensityGrid extends StatefulWidget {
  const IntensityGrid({
    super.key,
    required this.label,
    required this.values,
    required this.rows,
    required this.columns,
    required this.rowAxis,
    required this.columnAxis,
    required this.valueAxis,
    this.centre,
    this.ramp,
    this.readout,
    this.direction = TextDirection.ltr,
  });

  /// What it shows, for a screen reader.
  final String label;

  /// Row after row from the top, [rows] times [columns] numbers. NaN is a cell with nothing in it, which is not drawn.
  ///
  /// A `Float32List` or a `Float64List` holds many. Another list object is new data; one changed in place is not looked at again, and
  /// a `sublistView` of it is another object without a copy.
  final List<double> values;
  final int rows, columns;

  final PlotAxis rowAxis, columnAxis;

  /// The values at the two ends of the ramp, and how a value is said. An infinite value has the colour of the end it is past.
  final PlotAxis valueAxis;

  /// The value in the middle of the ramp, as far from one end as from the other, for values that go two ways from it.
  final double? centre;

  /// The colours; from the theme when null, [PlotRamp.diverging] with a [centre] and [PlotRamp.sequential] with none.
  final PlotRamp? ramp;

  /// The readout of one cell, for places the two axes do not say well, as the date of a day; [PlotWords.cell] when null.
  final String Function(int row, int column, double value)? readout;

  /// Which way the columns go. Time and frequency are read from left to right in every language, so it does not follow the text's.
  final TextDirection direction;

  @override
  State<IntensityGrid> createState() => _IntensityGridState();
}

typedef _Cell = ({int row, int column});

class _IntensityGridState extends State<IntensityGrid> implements PlotPointers {
  final _focus = FocusNode(debugLabel: 'grid');

  /// The image drawn, and the one being made to take its place.
  GridRaster? _raster, _next;
  List<double>? _measured;
  ({double least, double greatest})? _data;
  late PlotRamp _ramp;
  late ValueScale _scale;

  PlotWindow _x = const PlotWindow(), _y = const PlotWindow();
  Size _plot = Size.zero;

  _Cell? _cursor;
  Offset? _pointer;

  /// Whether the pointer moved last, and not the keyboard.
  bool _pointing = false;

  int get _rows => _filled ? widget.rows : 0;
  int get _columns => _filled ? widget.columns : 0;
  bool get _filled =>
      widget.rows > 0 &&
      widget.columns > 0 &&
      widget.values.length >= widget.rows * widget.columns;
  bool get _mirrored => widget.direction == TextDirection.rtl;

  @override
  void initState() {
    super.initState();
    _focus.addListener(_focusChanged);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _prepare();
  }

  @override
  void didUpdateWidget(IntensityGrid old) {
    super.didUpdateWidget(old);
    _prepare();
    if (old.rows != widget.rows || old.columns != widget.columns) {
      _x = _y = const PlotWindow();
      final cursor = _cursor;
      _cursor = cursor == null || _rows == 0
          ? null
          : (
              row: math.min(cursor.row, _rows - 1),
              column: math.min(cursor.column, _columns - 1),
            );
    }
  }

  @override
  void dispose() {
    _focus.dispose();
    _raster?.dispose();
    _next?.dispose();
    super.dispose();
  }

  void _focusChanged() {
    setState(() {
      if (!_focus.hasFocus) return;
      if (!_pointing) _cursor ??= _firstInView;
      ArrowKeys.of(context)?.letGo(_focus);
    });
  }

  /// Has the image made again when what it shows is another.
  void _prepare() {
    assert(
      widget.values.length == widget.rows * widget.columns,
      'a grid has rows times columns values',
    );
    final values = widget.values;
    if (!identical(values, _measured)) {
      _measured = values;
      _data = extentOf(values);
    }
    _scale = ValueScale(
      PlotScale.values(widget.valueAxis, _data),
      (widget.centre?.isFinite ?? false) ? widget.centre : null,
    );
    final look = LookTokens.of(context);
    _ramp =
        widget.ramp ??
        (widget.centre == null
            ? PlotRamp.sequential(look)
            : PlotRamp.diverging(look));
    final now = _next ?? _raster;
    if (now != null &&
        identical(now.values, values) &&
        now.rows == _rows &&
        now.columns == _columns &&
        now.ramp == _ramp &&
        now.scale.first == _scale.first &&
        now.scale.last == _scale.last) {
      return;
    }
    _next?.dispose();
    _next = null;
    if (_rows == 0) {
      _raster?.dispose();
      _raster = null;
      return;
    }
    _next = GridRaster(
      values: values,
      rows: _rows,
      columns: _columns,
      scale: _scale,
      ramp: _ramp,
      onReady: (raster) => setState(() {
        _raster?.dispose();
        _raster = raster;
        _next = null;
      }),
    );
  }

  double _flip(double x) => _mirrored ? _plot.width - x : x;

  _Cell? _cellAt(Offset? at) {
    if (at == null || _rows == 0 || _plot.isEmpty) return null;
    if (!(Offset.zero & _plot).contains(at)) return null;
    final x = _x.toWhole(_flip(at.dx) / _plot.width);
    final y = _y.toWhole(at.dy / _plot.height);
    return (
      row: (y * _rows).floor().clamp(0, _rows - 1),
      column: (x * _columns).floor().clamp(0, _columns - 1),
    );
  }

  _Cell? get _firstInView => _rows == 0
      ? null
      : (
          row: (_y.from * _rows + 1e-6).floor().clamp(0, _rows - 1),
          column: (_x.from * _columns + 1e-6).floor().clamp(0, _columns - 1),
        );

  Rect _rectOf(_Cell cell) {
    final left = _x.toView(cell.column / _columns) * _plot.width;
    final right = _x.toView((cell.column + 1) / _columns) * _plot.width;
    return Rect.fromLTRB(
      _flip(_mirrored ? right : left),
      _y.toView(cell.row / _rows) * _plot.height,
      _flip(_mirrored ? left : right),
      _y.toView((cell.row + 1) / _rows) * _plot.height,
    );
  }

  String _said(_Cell cell, PlotScale rows, PlotScale columns, PlotWords words) {
    final value = widget.values[cell.row * _columns + cell.column];
    if (widget.readout case final readout?) {
      return readout(cell.row, cell.column, value);
    }
    double at(PlotScale scale, int index, int count) =>
        scale.at(count == 1 ? 0 : index / (count - 1));
    return words.cell(
      rows.axis.format(at(rows, cell.row, _rows)),
      columns.axis.format(at(columns, cell.column, _columns)),
      value.isNaN ? words.missing : widget.valueAxis.format(value),
    );
  }

  // The pointers.

  @override
  bool claims(Offset from, Offset by, {required bool trackpad}) =>
      by.dx.abs() > by.dy.abs()
      ? _x.canPan(_across(-by.dx))
      : _y.canPan(_down(-by.dy));

  double _across(double by) =>
      _plot.width <= 0 ? 0 : by / _plot.width * _x.span * (_mirrored ? -1 : 1);
  double _down(double by) =>
      _plot.height <= 0 ? 0 : by / _plot.height * _y.span;

  Offset? _held;

  @override
  void dragStart(Offset from) => _held = from;

  @override
  void dragTo(Offset at) {
    final by = at - (_held ?? at);
    _held = at;
    transform(at, by, 1);
  }

  @override
  void dragEnd() => _held = null;

  @override
  void transform(Offset at, Offset by, double scale) => setState(() {
    if (_pointer != null) _pointer = at;
    _zoom(at, scale);
    _x = _x.panned(_across(-by.dx));
    _y = _y.panned(_down(-by.dy));
  });

  static const double _least = 4;

  (PlotWindow, PlotWindow) _zoomed(Offset at, double scale) => _plot.isEmpty
      ? (_x, _y)
      : (
          _x.zoomed(
            scale,
            _flip(at.dx) / _plot.width,
            _least / math.max(1, _columns),
          ),
          _y.zoomed(scale, at.dy / _plot.height, _least / math.max(1, _rows)),
        );

  void _zoom(Offset at, double scale) {
    final (x, y) = _zoomed(at, scale);
    _x = x;
    _y = y;
  }

  @override
  void tap(Offset at) {
    final cell = _cellAt(at);
    if (cell == null) return;
    setState(() {
      _cursor = cell;
      _pointing = false;
    });
    _focus.requestFocus();
  }

  @override
  void hover(Offset? at) {
    if (at == null && _pointer == null) return;
    if (_pointing && at != null && _cellAt(at) == _cellAt(_pointer)) {
      _pointer = at;
      return;
    }
    setState(() {
      _pointer = at;
      _pointing = at != null;
    });
  }

  @override
  VoidCallback? wheelPan(Offset at, Offset by) {
    final x = _x.panned(_across(by.dx)), y = _y.panned(_down(by.dy));
    final moves = _x.canPan(_across(by.dx)) || _y.canPan(_down(by.dy));
    if (!moves) return null;
    return () => setState(() {
      _x = x;
      _y = y;
    });
  }

  @override
  VoidCallback? wheelZoom(Offset at, double scale) =>
      _zoomed(at, scale) == (_x, _y)
      ? null
      : () => setState(() => _zoom(at, scale));

  // The keyboard.

  void _goTo(int row, int column) {
    final cell = (
      row: row.clamp(0, _rows - 1),
      column: column.clamp(0, _columns - 1),
    );
    setState(() {
      _pointing = false;
      _cursor = cell;
      _x = _x.showing(cell.column / _columns, (cell.column + 1) / _columns);
      _y = _y.showing(cell.row / _rows, (cell.row + 1) / _rows);
    });
  }

  void _step(int rows, int columns) {
    final now = _cursor ?? _firstInView;
    if (now != null) _goTo(now.row + rows, now.column + columns);
  }

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (event is KeyUpEvent || _rows == 0) return KeyEventResult.ignored;
    if (ArrowKeys.of(context)?.keyAt(node, event) case final result?) {
      setState(() {});
      return result;
    }
    final keys = HardwareKeyboard.instance;
    if (keys.isAltPressed) return KeyEventResult.ignored;
    final all = keys.isControlPressed || keys.isMetaPressed;
    final key = event.logicalKey;
    final now = _cursor ?? _firstInView!;
    if (key == LogicalKeyboardKey.home) {
      _goTo(all ? 0 : now.row, 0);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.end) {
      _goTo(all ? _rows - 1 : now.row, _columns - 1);
      return KeyEventResult.handled;
    }
    if (all) return KeyEventResult.ignored;
    final by = keys.isShiftPressed ? 10 : 1;
    final right = _mirrored ? -by : by;
    switch (key) {
      case LogicalKeyboardKey.arrowRight:
        _step(0, right);
      case LogicalKeyboardKey.arrowLeft:
        _step(0, -right);
      case LogicalKeyboardKey.arrowDown:
        _step(by, 0);
      case LogicalKeyboardKey.arrowUp:
        _step(-by, 0);
      default:
        final scale = zoomOf(event);
        if (scale == null) return KeyEventResult.ignored;
        _goTo(now.row, now.column);
        setState(() => _zoom(_rectOf(now).center, scale));
    }
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) => NotSelectable(child: _built(context));

  Widget _built(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final size = plotSize(box);
      final look = LookTokens.of(context);
      final words = PlotWords.of(context);
      final text = PlotReadout.labels(context);
      final rows = PlotScale.of(widget.rowAxis, _rows);
      final columns = PlotScale.of(widget.columnAxis, _columns);
      // On a narrow grid the ramp has a line of its own.
      final wide = size.width >= 360 * text.scaler.scale(10) / 10;
      final layout = PlotLayout(
        size: size,
        text: text,
        lineHeight: PlotReadout.heightOf(context),
        lines: wide ? 1 : 2,
        mirrored: _mirrored,
        vertical: (extent, most) => _marks(rows, _rows, _y, extent, most),
        horizontal: (extent, most) =>
            _marks(columns, _columns, _x, extent, most, mirrored: _mirrored),
      );
      _plot = layout.plot.size;

      final hovered = _pointing ? _cellAt(_pointer) : null;
      final cursor = _cursor;
      final rests = ArrowKeys.of(context)?.restsAt(_focus) ?? false;
      final shown = hovered ?? (_focus.hasFocus && !rests ? cursor : null);
      final said = shown == null ? '' : _said(shown, rows, columns, words);
      final readout = PlotReadout(said, live: hovered != null);
      final raster = _raster;
      return SizedBox.fromSize(
        size: size,
        child: Semantics(
          container: true,
          explicitChildNodes: true,
          label: widget.label,
          hint: words.gridHint,
          child: Stack(
            children: [
              Positioned.fill(
                child: RepaintBoundary(
                  child: CustomPaint(painter: AxesPainter(layout, look)),
                ),
              ),
              Positioned.fromRect(
                rect: layout.plot,
                child: PlotRegion(
                  pointers: this,
                  child: FocusRing(
                    radius: BorderRadius.circular(2),
                    child: ControlFocus(
                      focusNode: _focus,
                      canRequestFocus: _rows > 0,
                      // The cell the keyboard is at says it has the focus.
                      includeSemantics: false,
                      onKeyEvent: _key,
                      child: Stack(
                        children: [
                          Positioned.fill(
                            child: RepaintBoundary(
                              child: CustomPaint(
                                painter: GridPainter(
                                  raster:
                                      raster?.rows == _rows &&
                                          raster?.columns == _columns
                                      ? raster
                                      : null,
                                  x: _x,
                                  y: _y,
                                  mirrored: _mirrored,
                                ),
                              ),
                            ),
                          ),
                          if (cursor ?? _firstInView case final cell?)
                            _cell(cell, rows, columns, words),
                          if (shown != null)
                            Positioned.fill(
                              child: IgnorePointer(
                                child: CustomPaint(
                                  painter: _CellMark(_rectOf(shown), look),
                                ),
                              ),
                            ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
              if (layout.footer case final footer?)
                Positioned.fromRect(
                  rect: footer,
                  child: Flex(
                    direction: wide ? Axis.horizontal : Axis.vertical,
                    crossAxisAlignment: wide
                        ? CrossAxisAlignment.center
                        : CrossAxisAlignment.start,
                    children: [
                      if (wide) Expanded(child: readout),
                      if (_data != null && size.width >= 160)
                        Flexible(
                          child: _RampKey(
                            atEnd: wide,
                            ramp: _ramp,
                            scale: _scale,
                            ends: PlotScale.values(widget.valueAxis, _data),
                          ),
                        ),
                      if (!wide) Expanded(child: readout),
                    ],
                  ),
                ),
            ],
          ),
        ),
      );
    },
  );

  List<PlotMark> _marks(
    PlotScale scale,
    int count,
    PlotWindow window,
    double extent,
    int most, {
    bool mirrored = false,
  }) {
    if (count == 0 || extent <= 0) return const [];
    // Between the middles of the first and the last cell, where the axis' ends are.
    final span = math.max(1, count - 1);
    double index(double whole) =>
        ((whole * count - 0.5) / span).clamp(0.0, 1.0);
    final ticks = scale.ticks(
      index(window.from),
      index(window.from + window.span),
      most,
    );
    return [
      for (final tick in ticks)
        if (_placeOf(scale.fraction(tick.at), count, window) case final view
            when view > -1e-6 && view < 1 + 1e-6)
          (at: (mirrored ? 1 - view : view) * extent, label: tick.label),
    ];
  }

  double _placeOf(double fraction, int count, PlotWindow window) =>
      window.toView((count == 1 ? 0.5 : fraction * (count - 1) + 0.5) / count);

  /// The keyboard's cell as a screen reader finds it: another cell is another node, so that it is read as the focus comes to it.
  Widget _cell(_Cell cell, PlotScale rows, PlotScale columns, PlotWords words) {
    final bounds = Offset.zero & _plot;
    final at = _rectOf(cell);
    // One scrolled out of view stays at the edge, for its actions.
    final left = math.max(0.0, math.min(at.left, bounds.width - 1));
    final top = math.max(0.0, math.min(at.top, bounds.height - 1));
    return Positioned(
      key: ValueKey(cell),
      left: left,
      top: top,
      width: math.max(1.0, math.min(at.right, bounds.right) - left),
      height: math.max(1.0, math.min(at.bottom, bounds.bottom) - top),
      child: Semantics(
        container: true,
        label: _said(cell, rows, columns, words),
        focusable: true,
        focused: _focus.hasFocus,
        onFocus: _focus.requestFocus,
        customSemanticsActions: {
          CustomSemanticsAction(label: words.nextColumn): () => _step(0, 1),
          CustomSemanticsAction(label: words.previousColumn): () =>
              _step(0, -1),
          CustomSemanticsAction(label: words.nextRow): () => _step(1, 0),
          CustomSemanticsAction(label: words.previousRow): () => _step(-1, 0),
        },
      ),
    );
  }
}

class GridPainter extends CustomPainter {
  GridPainter({
    required this.raster,
    required this.x,
    required this.y,
    required this.mirrored,
  });

  final GridRaster? raster;
  final PlotWindow x, y;
  final bool mirrored;

  @override
  void paint(Canvas canvas, Size size) {
    final raster = this.raster;
    if (raster == null || size.isEmpty) return;
    final width = size.width / x.span / raster.columns;
    final height = size.height / y.span / raster.rows;
    final bounds = Offset.zero & size;
    canvas.clipRect(bounds);
    if (mirrored) {
      canvas.translate(size.width, 0);
      canvas.scale(-1, 1);
    }
    // Cells large enough to be told apart have a gap between them, which shows what is under the grid.
    final gap = ((math.min(width, height) - 6) / 3).clamp(0.0, 2.0);
    if (gap > 0) canvas.saveLayer(bounds, Paint());
    final left = -x.from * raster.columns * width;
    final top = -y.from * raster.rows * height;
    final paint = Paint()
      ..isAntiAlias = false
      ..filterQuality = width < 1 || height < 1
          ? FilterQuality.medium
          : FilterQuality.none;
    for (final (:cells, :image) in raster.tiles) {
      final to = Rect.fromLTRB(
        left + cells.left * width,
        top + cells.top * height,
        left + cells.right * width,
        top + cells.bottom * height,
      );
      if (!to.overlaps(bounds)) continue;
      canvas.drawImageRect(
        image,
        Rect.fromLTWH(0, 0, cells.width, cells.height),
        to,
        paint,
      );
    }
    if (gap > 0) {
      final clear = Paint()
        ..blendMode = BlendMode.clear
        ..strokeWidth = gap;
      for (var i = (-left / width).ceil(); left + i * width < size.width; i++) {
        final at = left + i * width;
        canvas.drawLine(Offset(at, 0), Offset(at, size.height), clear);
      }
      for (
        var i = (-top / height).ceil();
        top + i * height < size.height;
        i++
      ) {
        final at = top + i * height;
        canvas.drawLine(Offset(0, at), Offset(size.width, at), clear);
      }
      canvas.restore();
    }
  }

  @override
  bool shouldRepaint(GridPainter old) =>
      old.raster != raster ||
      old.x != x ||
      old.y != y ||
      old.mirrored != mirrored;
}

/// A line around the cell that is read out, in the text's colour within the ground's, to be seen on every colour of a ramp.
class _CellMark extends CustomPainter {
  _CellMark(this.cell, this.look);

  final Rect cell;
  final LookTokens look;

  @override
  void paint(Canvas canvas, Size size) {
    final around = Rect.fromCenter(
      center: cell.center,
      width: math.max(6, cell.width),
      height: math.max(6, cell.height),
    );
    final paint = Paint()..style = PaintingStyle.stroke;
    canvas.clipRect((Offset.zero & size).inflate(2));
    canvas.drawRect(
      around.inflate(0.5),
      paint
        ..color = look.surface
        ..strokeWidth = 4,
    );
    canvas.drawRect(
      around,
      paint
        ..color = look.text
        ..strokeWidth = 2,
    );
  }

  @override
  bool shouldRepaint(_CellMark old) => old.cell != cell || old.look != look;
}

/// The ramp between the values at its ends.
class _RampKey extends StatelessWidget {
  const _RampKey({
    required this.atEnd,
    required this.ramp,
    required this.scale,
    required this.ends,
  });

  final bool atEnd;

  final PlotRamp ramp;
  final ValueScale scale;
  final PlotScale ends;

  @override
  Widget build(BuildContext context) {
    final style = PlotReadout.labels(context).style;
    Widget end(double value) => Flexible(
      child: Text(
        ends.axis.format(value),
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: style,
      ),
    );
    return ExcludeSemantics(
      child: Row(
        mainAxisAlignment: atEnd
            ? MainAxisAlignment.end
            : MainAxisAlignment.start,
        children: [
          end(ends.first),
          const SizedBox(width: 6),
          Container(
            width: 96,
            height: 8,
            decoration: BoxDecoration(
              borderRadius: BorderRadius.circular(2),
              gradient: LinearGradient(
                begin: AlignmentDirectional.centerStart,
                end: AlignmentDirectional.centerEnd,
                colors: [
                  for (var i = 0; i <= 16; i++)
                    ramp.at(scale.at(ends.at(i / 16))),
                ],
              ),
            ),
          ),
          const SizedBox(width: 6),
          end(ends.last),
        ],
      ),
    );
  }
}
