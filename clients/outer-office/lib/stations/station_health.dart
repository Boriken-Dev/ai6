import 'package:material_ui/material_ui.dart';

import '../main.dart';
import '../theme/oo_theme.dart';

/// How a Station stands. Its word, sign and colour come from here and nowhere else, so no
/// place draws a sign that says other than the word beside it.
enum StationHealth {
  online('Online', 'Online', Icons.check_circle),
  degraded('Degraded', 'Degraded', Icons.warning_amber),
  stopped('Stopped on purpose', 'Stopped', Icons.stop_circle_outlined),
  dark('Dark', 'Dark', Icons.link_off);

  const StationHealth(this.word, this.label, this.icon);

  final String word;

  /// The short word a count and a filter take.
  final String label;
  final IconData icon;

  static StationHealth of(StationSummary station) => !station.healthy
      ? (station.stopped != null ? stopped : dark)
      : station.degraded.isNotEmpty
      ? degraded
      : online;

  Color color(OoTokens tokens) => switch (this) {
    online => tokens.success,
    degraded => tokens.warning,
    stopped => tokens.muted,
    dark => tokens.danger,
  };
}

/// A Theater's sign: what is wrong with it when something is, else where it is, with no colour
/// of its own.
({IconData icon, Color? color}) theaterSign(
  TheaterSummary theater,
  OoTokens tokens,
) {
  if (theater.unavailable != null) {
    return (icon: Icons.link_off, color: tokens.danger);
  }
  if (theater.unfit) {
    return (icon: Icons.build_outlined, color: tokens.warning);
  }
  final where = theater.access == 'local'
      ? Icons.computer
      : Icons.cloud_outlined;
  return (icon: where, color: null);
}
