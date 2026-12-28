import 'dart:async';

/// The time of day a [WallTimer] and the like go by; a test's own in caney's tests.
DateTime Function() timeOfDay = DateTime.now;

/// A timer that counts the time the computer slept too, which a [Timer] does not on every system: it ends within two seconds of the
/// waking. A clock that is set back does not lengthen it.
final class WallTimer implements Timer {
  WallTimer(Duration time, this._then)
    : _left = time,
      _until = timeOfDay().add(time) {
    _wait();
  }

  static const _slice = Duration(seconds: 2);

  final void Function() _then;
  final DateTime _until;
  Duration _left;
  Timer? _timer;

  /// When it last ran, as it is called too: much longer ago than two seconds, nothing ran meanwhile.
  DateTime get ran => _ran;
  DateTime _ran = timeOfDay();

  void _wait() {
    _ran = timeOfDay();
    final next = _left < _slice ? _left : _slice;
    _timer = Timer(next, () {
      _left -= next;
      if (_left > Duration.zero && timeOfDay().isBefore(_until)) return _wait();
      _timer = null;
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
  int get tick => isActive ? 0 : 1;
}
