import 'dart:math' as math;
import 'dart:ui' show ClipOp, PointMode;

import 'package:flutter/widgets.dart';

import '../../look.dart';
import 'series_shape.dart';

/// The curve, strong within the range and quiet outside it.
class CurvePainter extends CustomPainter {
  CurvePainter({required this.shape, required this.look, required this.range});

  final SeriesShape shape;
  final LookTokens look;

  /// Where the range is, from the plot's left; null for none.
  final (double, double)? range;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.isEmpty) return;
    canvas.clipRect(Offset.zero & size);
    final range = this.range;
    if (range == null) return _curve(canvas, look.accent);
    final within = Rect.fromLTRB(
      math.min(range.$1, range.$2),
      0,
      math.max(range.$1, range.$2),
      size.height,
    );
    canvas.drawRect(within, Paint()..color = look.accent.withValues(alpha: .1));
    canvas.save();
    canvas.clipRect(within, clipOp: ClipOp.difference);
    _curve(canvas, look.muted.withValues(alpha: .55));
    canvas.restore();
    canvas.clipRect(within);
    _curve(canvas, look.accent);
  }

  void _curve(Canvas canvas, Color color) {
    canvas.drawPath(
      shape.area,
      Paint()..color = color.withValues(alpha: color.a * .2),
    );
    final line = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = 1.5
      ..strokeJoin = StrokeJoin.round
      ..strokeCap = StrokeCap.round;
    canvas.drawPath(shape.line, line);
    if (shape.alone.isNotEmpty) {
      canvas.drawPoints(PointMode.points, shape.alone, line..strokeWidth = 4);
    }
  }

  @override
  bool shouldRepaint(CurvePainter old) =>
      old.shape != shape || old.look != look || old.range != range;
}

/// What lies over the curve: the place read out, the position and the handles, by their distance from the plot's left.
class MarksPainter extends CustomPainter {
  MarksPainter({
    required this.look,
    required this.side,
    required this.read,
    required this.position,
    required this.handles,
  });

  final LookTokens look;

  /// How much wider than the plot this is, on each side.
  final double side;
  final ({double x, double? y})? read;
  final double? position;
  final List<({double x, bool active})> handles;

  @override
  void paint(Canvas canvas, Size size) {
    canvas.translate(side, 0);
    final width = size.width - side * 2;
    bool seen(double x) => x >= -0.5 && x <= width + 0.5;
    final paint = Paint()..strokeCap = StrokeCap.round;
    for (final (:x, :active) in handles) {
      if (!seen(x)) continue;
      paint
        ..color = look.accent
        ..strokeWidth = active ? 2.5 : 1.5;
      canvas.drawLine(Offset(x, 1), Offset(x, size.height - 1), paint);
      final mark = RRect.fromRectAndRadius(
        Rect.fromCenter(
          center: Offset(x, size.height / 2),
          width: active ? 8 : 6,
          height: math.min(28, size.height),
        ),
        const Radius.circular(4),
      );
      canvas.drawRRect(mark.inflate(1.5), paint..color = look.surface);
      canvas.drawRRect(mark, paint..color = look.accent);
    }
    if (position case final x? when seen(x)) {
      paint
        ..color = look.text
        ..strokeWidth = 1.5;
      canvas.drawLine(Offset(x, 3), Offset(x, size.height), paint);
      canvas.drawCircle(Offset(x, 3), 3.5, paint);
    }
    if (read case (:final x, :final y)? when seen(x)) {
      paint
        ..color = look.muted
        ..strokeWidth = 1;
      canvas.drawLine(Offset(x, 0), Offset(x, size.height), paint);
      if (y != null && y >= 0 && y <= size.height) {
        canvas.drawCircle(Offset(x, y), 5.5, paint..color = look.surface);
        canvas.drawCircle(Offset(x, y), 4, paint..color = look.accent);
      }
    }
  }

  @override
  bool shouldRepaint(MarksPainter old) => true;
}
