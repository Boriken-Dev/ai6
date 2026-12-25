import 'dart:math' as math;

import 'package:flutter/foundation.dart';

/// The part of an axis that is in view, in fractions of the whole.
///
/// It keeps its span and not its end, so that a pan leaves the scale the same to the last bit.
@immutable
class PlotWindow {
  const PlotWindow([this.from = 0, this.span = 1]);

  final double from, span;

  double toView(double whole) => (whole - from) / span;
  double toWhole(double view) => from + view * span;

  PlotWindow panned(double by) =>
      PlotWindow((from + by).clamp(0, 1 - span), span);

  /// Whether it can go that way, by more than rounding.
  bool canPan(double by) => (panned(by).from - from).abs() > span * 1e-9;

  /// [factor] times as near, what is at [view] staying there, and never less than [least] in view.
  PlotWindow zoomed(double factor, double view, double least) {
    if (!factor.isFinite || factor <= 0) return this;
    final double next = (span / factor).clamp(math.min(1.0, least), 1.0);
    if (next == span) return this;
    return PlotWindow((toWhole(view) - view * next).clamp(0.0, 1 - next), next);
  }

  /// The least pan that has [low] to [high] in view.
  PlotWindow showing(double low, double high) {
    if (low < from) return panned(low - from);
    final over = high - (from + span);
    return over > 0 ? panned(math.min(over, low - from)) : this;
  }

  @override
  bool operator ==(Object other) =>
      other is PlotWindow && other.from == from && other.span == span;

  @override
  int get hashCode => Object.hash(from, span);
}
