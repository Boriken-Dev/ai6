import 'dart:math' as math;
import 'dart:ui';

/// Contrast ratio of two opaque colours, as WCAG 2 defines it (1 to 21).
double contrastRatio(Color a, Color b) {
  final la = a.computeLuminance();
  final lb = b.computeLuminance();
  final hi = math.max(la, lb);
  final lo = math.min(la, lb);
  return (hi + 0.05) / (lo + 0.05);
}
