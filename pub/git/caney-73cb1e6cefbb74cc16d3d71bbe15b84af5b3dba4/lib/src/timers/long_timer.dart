import 'dart:async';

/// A wait by elapsed time, as a [Timer], of any length.
///
/// A browser counts a timer's milliseconds in 32 signed bits, about 24.8 days, and ends a longer one at once: this waits
/// such a time in turns. Time the computer slept is not counted everywhere; `ClockTimer` is for that.
final class LongTimer implements Timer {
  LongTimer(Duration time, this._then) {
    _wait(time.isNegative ? Duration.zero : time);
  }

  static const _turn = Duration(days: 20);

  final void Function() _then;
  Timer? _timer;
  int _ticks = 0;

  void _wait(Duration left) {
    final next = left < _turn ? left : _turn;
    _timer = Timer(next, () {
      if (left > next) return _wait(left - next);
      _timer = null;
      _ticks = 1;
      _then();
    });
  }

  @override
  void cancel() {
    _timer?.cancel();
    _timer = null;
  }

  @override
  bool get isActive => _timer != null;

  @override
  int get tick => _ticks;
}
