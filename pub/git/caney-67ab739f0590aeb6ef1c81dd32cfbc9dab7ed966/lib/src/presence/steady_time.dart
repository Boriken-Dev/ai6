import 'package:clock/clock.dart';

import '../timers/clock_timer.dart' show timeOfDay;

/// Time that goes on while the computer sleeps, which a [Stopwatch] does not on every system, and never goes back, which the time of day
/// does as somebody sets it. A clock that is set forward counts as time that passed.
final class SteadyTime {
  // What is less is the two clocks' own difference.
  static const _jump = Duration(seconds: 1);

  final DateTime _start = timeOfDay();
  final Stopwatch _watch = clock.stopwatch()..start();
  // By how much the time of day went further than the stopwatch, as it was seen last.
  Duration _lead = Duration.zero;
  Duration _slept = Duration.zero;
  // Each sleep, from and until; one is seen as [now] is read.
  final _sleeps = <(Duration, Duration)>[];

  Duration get now {
    final counted = _watch.elapsed;
    final jump = timeOfDay().difference(_start) - counted - _lead;
    if (jump.abs() > _jump) {
      _lead += jump;
      if (jump > Duration.zero) {
        final from = counted + _slept;
        _sleeps.add((from, from + jump));
        _slept += jump;
      }
    }
    return counted + _slept;
  }

  /// When a touch was that a system says was [idle] ago, [at] then: at the earliest and at the latest. A system may count by a clock
  /// that stands while the computer sleeps, so a touch that seems to come before a waking may have come before the sleep, and before each one earlier.
  (Duration, Duration) touch(Duration at, Duration idle) {
    var latest = at - idle, earliest = latest;
    for (final (from, until) in _sleeps.reversed) {
      if (earliest > until + slack) break;
      // Nobody touches a computer that sleeps.
      if (latest > from && latest <= until + slack) latest = from;
      earliest -= until - from;
    }
    return (earliest, latest);
  }

  /// How exact a system's count is.
  static const slack = Duration(milliseconds: 100);
}
