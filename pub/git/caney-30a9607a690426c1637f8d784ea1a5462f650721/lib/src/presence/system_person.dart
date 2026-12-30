import 'dart:async';

import '../timers/clock_timer.dart' show timeOfDay;
import 'person_here.dart';

/// What one system says of the person. A call may throw: [SystemPersonHere] contains it.
abstract interface class PersonSystem {
  Future<PersonHereReach> reach();
  Future<Duration?> untouchedFor();

  /// Hears the system until [stop], and [tell]s what it says, however often; [PersonEvent.locked] at once where it is locked already.
  /// Never called twice without a [stop] between.
  Future<void> listen(void Function(PersonEvent event) tell);

  /// Completes once nothing of [listen] is left.
  Future<void> stop();
}

/// How long to wait before a system that failed is asked for the [failures]th time again: a second, and longer each time up to a minute.
Duration pauseAfter(int failures) {
  final seconds = failures < 1 ? 1 : 1 << (failures - 1).clamp(0, 6);
  return Duration(seconds: seconds < 60 ? seconds : 60);
}

/// A system that says nothing.
final class SilentSystem implements PersonSystem {
  const SilentSystem();

  @override
  Future<PersonHereReach> reach() async => PersonHereReach.nothing;

  @override
  Future<Duration?> untouchedFor() async => null;

  @override
  Future<void> listen(void Function(PersonEvent event) tell) async {}

  @override
  Future<void> stop() async {}
}

/// [PersonHere] over a [PersonSystem]: it listens while somebody does, and tells each change once.
final class SystemPersonHere implements PersonHere {
  SystemPersonHere(this.system);

  final PersonSystem system;

  final _listeners = <MultiStreamController<PersonEvent>>{};
  // One after another: a stop waits for the start before it. Made as it is first used: a widget test never runs what follows a future that
  // was made in its `setUp`.
  late Future<void> _work = Future.value();
  bool _listening = false;
  // What a stopped round still says is dropped.
  int _round = 0;
  bool? _locked, _asleep;
  DateTime? _slept;

  // The messages of one sleep come closer together. A later one is another sleep's, after a waking nobody told.
  static const _oneSleep = Duration(seconds: 5);

  @override
  Future<PersonHereReach> reach() async {
    try {
      return await system.reach();
    } on Object {
      return PersonHereReach.nothing;
    }
  }

  @override
  Future<Duration?> untouchedFor() async {
    try {
      final time = await system.untouchedFor();
      return time == null || time.isNegative ? null : time;
    } on Object {
      return null;
    }
  }

  @override
  late final Stream<PersonEvent> events = Stream.multi((listener) {
    _listeners.add(listener);
    if (_locked ?? false) listener.add(PersonEvent.locked);
    listener.onCancel = () {
      _listeners.remove(listener);
      return _settle();
    };
    _settle();
  }, isBroadcast: true);

  Future<void> _settle() => _work = _work.then((_) async {
    if (_listeners.isNotEmpty == _listening) return;
    _listening = !_listening;
    final round = ++_round;
    try {
      if (_listening) {
        await system.listen((event) {
          if (round == _round) _tell(event);
        });
      } else {
        _locked = _asleep = null;
        await system.stop();
      }
    } on Object {
      // A system that cannot be listened to tells nothing.
    }
  });

  void _tell(PersonEvent event) {
    switch (event) {
      case PersonEvent.locked || PersonEvent.unlocked:
        final now = event == PersonEvent.locked;
        if (_locked == now) return;
        _locked = now;
        // A computer that is unlocked is awake.
        if (!now) _asleep = null;
      case PersonEvent.sleeping || PersonEvent.woke:
        final now = event == PersonEvent.sleeping;
        final time = timeOfDay(), slept = _slept;
        if (_asleep == now &&
            !(now &&
                slept != null &&
                time.difference(slept).abs() >= _oneSleep)) {
          return;
        }
        _asleep = now;
        if (now) _slept = time;
    }
    for (final listener in _listeners.toList()) {
      listener.add(event);
    }
  }
}
