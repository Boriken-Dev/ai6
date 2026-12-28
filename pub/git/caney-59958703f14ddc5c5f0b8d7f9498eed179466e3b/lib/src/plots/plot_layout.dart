import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';

/// Text of one style, measured and painted.
@immutable
class PlotText {
  const PlotText(this.style, this.scaler, this.direction);

  final TextStyle style;
  final TextScaler scaler;
  final TextDirection direction;

  TextPainter _laid(String text) => TextPainter(
    text: TextSpan(text: text, style: style),
    textScaler: scaler,
    textDirection: direction,
    maxLines: 1,
  )..layout();

  Size size(String text) {
    final painter = _laid(text);
    final size = painter.size;
    painter.dispose();
    return size;
  }

  /// Paints it where [place] says for its size; false where that gave nothing.
  bool paint(Canvas canvas, String text, Offset? Function(Size size) place) {
    final painter = _laid(text);
    final at = place(painter.size);
    if (at != null) painter.paint(canvas, at);
    painter.dispose();
    return at != null;
  }

  @override
  bool operator ==(Object other) =>
      other is PlotText &&
      other.style == style &&
      other.scaler == scaler &&
      other.direction == direction;

  @override
  int get hashCode => Object.hash(style, scaler, direction);
}

/// A label at a distance along the plot's side.
typedef PlotMark = ({double at, String label});

/// Where the plot, its labels and the line under them go in the room there is. What does not fit is left out, the line first.
class PlotLayout {
  PlotLayout({
    required this.size,
    required this.text,
    required double lineHeight,
    required int lines,
    required this.mirrored,
    double top = 0,
    double side = 0,
    required List<PlotMark> Function(double extent, int most) vertical,
    required List<PlotMark> Function(double extent, int most) horizontal,
  }) {
    final line = text.size('0').height;
    final below = line + _gap;
    final foot = lineHeight * lines + _gap;
    const least = 24.0;
    final hasFoot = size.height >= top + least + below + foot;
    final hasBelow = size.height >= top + least + below;
    final height = math.max(
      0.0,
      size.height - top - (hasBelow ? below : 0) - (hasFoot ? foot : 0),
    );
    marksDown = hasBelow ? vertical(height, (height / (line * 2)).floor()) : [];
    var gutter = 0.0;
    for (final mark in marksDown) {
      gutter = math.max(gutter, text.size(mark.label).width);
    }
    if (gutter > 0) gutter += _gap;
    if (gutter > size.width * 0.4) {
      gutter = 0;
      marksDown = [];
    }
    final start = gutter;
    final width = math.max(0.0, size.width - start - side * 2);
    plot = Rect.fromLTWH(
      mirrored
          ? math.min(side, size.width)
          : math.min(start + side, size.width),
      math.min(top, size.height),
      width,
      height,
    );
    marksBelow = hasBelow
        ? horizontal(width, (width / (line * 5)).floor())
        : [];
    footer = hasFoot
        ? Rect.fromLTRB(0, size.height - foot + _gap, size.width, size.height)
        : null;
  }

  static const double _gap = 8;

  final Size size;
  final PlotText text;
  final bool mirrored;
  late final Rect plot;
  late final Rect? footer;

  /// The labels beside the plot, from its top, and those under it, from its left.
  late List<PlotMark> marksDown;
  late final List<PlotMark> marksBelow;
}

/// The labels of both axes and, where [lines], a hairline across the plot at each value beside it.
class AxesPainter extends CustomPainter {
  AxesPainter(this.layout, this.look, {this.lines = false, this.side = 0});

  final PlotLayout layout;
  final LookTokens look;
  final bool lines;
  final double side;

  @override
  void paint(Canvas canvas, Size size) {
    final plot = layout.plot;
    if (plot.isEmpty) return;
    final hairline = Paint()
      ..color = look.border.withValues(alpha: look.border.a * .6)
      ..strokeWidth = 1;
    double? last;
    for (final mark in layout.marksDown) {
      // On whole pixels a hairline is one pixel wide.
      final y = (plot.top + mark.at).floorToDouble() + 0.5;
      if (lines) {
        canvas.drawLine(Offset(plot.left, y), Offset(plot.right, y), hairline);
      }
      layout.text.paint(canvas, mark.label, (label) {
        final top = plot.top + mark.at - label.height / 2;
        if (last != null && (top - last!).abs() < label.height) return null;
        last = top;
        final held = top.clamp(0.0, math.max(0.0, size.height - label.height));
        return Offset(
          layout.mirrored
              ? plot.right + side + PlotLayout._gap
              : plot.left - side - PlotLayout._gap - label.width,
          held.toDouble(),
        );
      });
    }
    final taken = <(double, double)>[];
    for (final mark in layout.marksBelow) {
      layout.text.paint(canvas, mark.label, (label) {
        final left = (plot.left + mark.at - label.width / 2).clamp(
          0.0,
          math.max(0.0, size.width - label.width),
        );
        final right = left + label.width;
        if (taken.any((each) => left < each.$2 + 8 && right > each.$1 - 8)) {
          return null;
        }
        taken.add((left.toDouble(), right));
        return Offset(left.toDouble(), plot.bottom + PlotLayout._gap / 2);
      });
    }
  }

  @override
  bool shouldRepaint(AxesPainter old) =>
      old.look != look ||
      old.lines != lines ||
      old.layout.plot != layout.plot ||
      old.layout.size != layout.size ||
      old.layout.text != layout.text ||
      old.layout.mirrored != layout.mirrored ||
      !listEquals(old.layout.marksDown, layout.marksDown) ||
      !listEquals(old.layout.marksBelow, layout.marksBelow);
}

/// The line under a plot that says what is under the pointer or the keyboard.
class PlotReadout extends StatelessWidget {
  const PlotReadout(this.text, {super.key, required this.live});

  final String text;

  /// Whether a screen reader is told it as it changes: so for the pointer's, while the keyboard's is the focused thing's own words.
  final bool live;

  static TextStyle styleOf(BuildContext context) =>
      (Theme.of(context).textTheme.bodySmall ?? const TextStyle()).copyWith(
        color: LookTokens.of(context).text,
        fontFeatures: const [FontFeature.tabularFigures()],
      );

  /// How high one line of it is.
  static double heightOf(BuildContext context) => PlotText(
    styleOf(context),
    MediaQuery.textScalerOf(context),
    TextDirection.ltr,
  ).size('0').height;

  static PlotText labels(BuildContext context) => PlotText(
    (Theme.of(context).textTheme.labelSmall ?? const TextStyle()).copyWith(
      color: LookTokens.of(context).muted,
      fontWeight: FontWeight.w400,
      letterSpacing: 0,
      fontFeatures: const [FontFeature.tabularFigures()],
    ),
    MediaQuery.textScalerOf(context),
    Directionality.of(context),
  );

  @override
  Widget build(BuildContext context) {
    final line = Text(
      text,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      style: styleOf(context),
    );
    return live
        ? Semantics(container: true, liveRegion: true, child: line)
        : ExcludeSemantics(child: line);
  }
}

/// The room a plot has, and a size of its own where that has no end.
Size plotSize(BoxConstraints box) => box.constrain(
  Size(
    box.hasBoundedWidth ? box.maxWidth : 640,
    box.hasBoundedHeight ? box.maxHeight : 240,
  ),
);
