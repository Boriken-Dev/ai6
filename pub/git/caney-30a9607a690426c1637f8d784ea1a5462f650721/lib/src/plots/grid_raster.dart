import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'plot_axis.dart';
import 'plot_ramp.dart';

/// How a grid's values become places on a ramp.
class ValueScale {
  ValueScale(PlotScale scale, double? centre)
    : first = centre == null ? scale.first : centre - _reach(scale, centre),
      last = centre == null ? scale.last : centre + _reach(scale, centre);

  /// The same distance to both sides of the centre is the same distance on the ramp.
  static double _reach(PlotScale scale, double centre) =>
      math.max((scale.first - centre).abs(), (scale.last - centre).abs());

  final double first, last;

  /// From 0 to 1; NaN for a value that is not finite, which is a missing one.
  double at(double value) {
    if (!value.isFinite) return double.nan;
    if (first == last) return 0.5;
    final t = (value / 2 - first / 2) / (last / 2 - first / 2);
    return t < 0 ? 0 : (t > 1 ? 1 : t);
  }
}

/// A grid's cells as images of one pixel a cell, made once and drawn at any size.
class GridRaster {
  GridRaster({
    required this.values,
    required this.rows,
    required this.columns,
    required this.scale,
    required this.ramp,
    required this.onReady,
  }) {
    final colours = ramp.pixels(_colours);
    for (var top = 0; top < rows; top += side) {
      for (var left = 0; left < columns; left += side) {
        final height = math.min(side, rows - top);
        final width = math.min(side, columns - left);
        _wanted++;
        ui.decodeImageFromPixels(
          _pixels(colours, top, left, height, width),
          width,
          height,
          ui.PixelFormat.rgba8888,
          (image) => _made(
            ui.Rect.fromLTWH(
              left.toDouble(),
              top.toDouble(),
              width.toDouble(),
              height.toDouble(),
            ),
            image,
          ),
        );
      }
    }
  }

  /// The most cells along an image: every graphics card takes one this large.
  static const int side = 2048;
  static const int _colours = 256;

  final List<double> values;
  final int rows, columns;
  final ValueScale scale;
  final PlotRamp ramp;

  /// All of it is there to be drawn.
  final void Function(GridRaster raster) onReady;

  final tiles = <({ui.Rect cells, ui.Image image})>[];
  int _wanted = 0;
  bool _disposed = false;

  bool get ready => tiles.length == _wanted;

  Uint8List _pixels(
    Uint32List colours,
    int top,
    int left,
    int height,
    int width,
  ) {
    final pixels = Uint32List(width * height);
    var to = 0;
    for (var row = top; row < top + height; row++) {
      final from = row * columns + left;
      for (var i = from; i < from + width; i++, to++) {
        final t = scale.at(values[i]);
        // Missing stays clear.
        if (!t.isNaN) pixels[to] = colours[(t * (_colours - 1)).round()];
      }
    }
    return pixels.buffer.asUint8List();
  }

  void _made(ui.Rect cells, ui.Image image) {
    if (_disposed) return image.dispose();
    tiles.add((cells: cells, image: image));
    if (ready) onReady(this);
  }

  void dispose() {
    _disposed = true;
    for (final tile in tiles) {
      tile.image.dispose();
    }
    tiles.clear();
  }
}
