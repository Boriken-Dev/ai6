import 'package:clock/clock.dart';

/// The seconds left of a wait, by the time that passed and not by a count of ticks: a timer of a hidden page or a
/// sleeping machine runs late.
class Countdown {
  Countdown(this.seconds);

  final int seconds;
  final _began = clock.now();
  final _watch = Stopwatch()..start();

  /// Rounded up; 0 once it is over. By the larger of the wall clock, which a person may set back, and the monotonic
  /// one, which sleep stops on some platforms and a test does not move.
  int get left {
    final wall = clock.now().difference(_began);
    final passed = wall > _watch.elapsed ? wall : _watch.elapsed;
    final left = Duration(seconds: seconds) - passed;
    return left <= Duration.zero ? 0 : (left.inMilliseconds + 999) ~/ 1000;
  }
}
