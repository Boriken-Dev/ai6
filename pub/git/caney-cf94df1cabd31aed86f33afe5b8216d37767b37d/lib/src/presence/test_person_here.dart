import 'package:clock/clock.dart';

import 'flutter_touches.dart'
    if (dart.library.js_interop) 'browser_touches.dart';
import 'person_here.dart';
import 'system_person.dart';

/// Stands in for the person and their computer in a widget test, from when it is made until [dispose]; one at a time. It counts by the
/// test's own time: `pump(const Duration(minutes: 5))` is five minutes without a touch.
///
/// `flutter test` hears nothing of the computer without it: [personHere] can tell nothing there.
final class TestPersonHere {
  TestPersonHere({
    this.reach = const PersonHereReach(
      idle: IdleReach.computer,
      lock: true,
      sleep: true,
    ),
  }) {
    if (personHereForTesting != null) {
      throw StateError('A TestPersonHere is in place already.');
    }
    personHereForTesting = SystemPersonHere(_system);
    _unheard = appTouches.listen(touch);
  }

  late final _TestSystem _system = _TestSystem(this);
  late final void Function() _unheard;
  DateTime _touched = clock.now();

  /// What the system says that it can tell. With [IdleReach.none] it does not say how long nobody touched the computer.
  PersonHereReach reach;

  /// The person touches the computer in another program. The tester's taps and keys count by themselves.
  void touch() => _touched = clock.now();

  /// The system tells [event], as often as it is called.
  void tell(PersonEvent event) => _system.tell?.call(event);

  /// Whether somebody listens to `personHere.events`.
  bool get listened => _system.tell != null;

  /// Puts back what was there; call it once the widgets that use it are gone.
  void dispose() {
    _unheard();
    personHereForTesting = null;
  }
}

final class _TestSystem implements PersonSystem {
  _TestSystem(this._test);

  final TestPersonHere _test;
  void Function(PersonEvent event)? tell;

  @override
  Future<PersonHereReach> reach() async => _test.reach;

  @override
  Future<Duration?> untouchedFor() async => _test.reach.idle == IdleReach.none
      ? null
      : clock.now().difference(_test._touched);

  @override
  Future<void> listen(void Function(PersonEvent event) tell) async =>
      this.tell = tell;

  @override
  Future<void> stop() async => tell = null;
}
