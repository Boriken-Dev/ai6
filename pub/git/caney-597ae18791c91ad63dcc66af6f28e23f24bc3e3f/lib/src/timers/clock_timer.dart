import 'dart:async';

/// The time of day a [ClockTimer] and the like go by; a test's own in caney's tests.
DateTime Function() timeOfDay = DateTime.now;

/// When [timer] last looked at the clock, as it was made too: much longer ago than two seconds, nothing ran
/// meanwhile. For caney's own watch of a person's absence; `timers.dart` does not give it out.
DateTime lastLooked(ClockTimer timer) => timer._ran;

/// A wait by the time of day, of any length: it counts the time the computer slept, which a [Timer] does not on every system,
/// and ends within two seconds of the waking. A clock that is set forward ends it sooner; one set back does not lengthen it.
///
/// For a wait that is to last while the app runs, whatever the clock says, `LongTimer` is the one.
final class ClockTimer implements Timer {
  /// Ends [time] from now.
  ClockTimer(Duration time, void Function() then)
    : this._(time, timeOfDay(), then);

  /// Ends at [moment] by the clock, or once the time there was until it as this was made has been counted: whichever is
  /// first. A moment that has passed ends it at once, after the call.
  ClockTimer.until(DateTime moment, void Function() then)
    : this._(moment.difference(timeOfDay()), moment, then, at: true);

  ClockTimer._(Duration time, DateTime from, this._then, {bool at = false})
    : _left = time.isNegative ? Duration.zero : time,
      _until = at ? from : from.add(time) {
    _wait();
  }

  static const _slice = Duration(seconds: 2);

  final void Function() _then;
  final DateTime _until;
  Duration _left;
  Timer? _timer;

  DateTime _ran = timeOfDay();
  int _ticks = 0;

  void _wait() {
    _ran = timeOfDay();
    final next = _left < _slice ? _left : _slice;
    _timer = Timer(next, () {
      _left -= next;
      if (_left > Duration.zero && timeOfDay().isBefore(_until)) return _wait();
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
