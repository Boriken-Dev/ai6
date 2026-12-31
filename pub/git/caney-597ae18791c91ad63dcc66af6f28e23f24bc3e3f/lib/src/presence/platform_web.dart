import 'app_touches.dart';
import 'browser_touches.dart';
import 'person_here.dart';
import 'system_person.dart';

PersonHere createPersonHere() => SystemPersonHere(BrowserPerson(appTouches));

/// A page hears its own input alone. It can tell neither a lock nor a sleep: a page the browser froze or slowed down looks the same.
final class BrowserPerson implements PersonSystem {
  BrowserPerson(this._touches);

  final AppTouches _touches;

  @override
  Future<PersonHereReach> reach() async =>
      const PersonHereReach(idle: IdleReach.app, lock: false, sleep: false);

  @override
  Future<Duration?> untouchedFor() async {
    _touches.keep();
    return _touches.untouchedFor;
  }

  @override
  Future<void> listen(void Function(PersonEvent event) tell) async {}

  @override
  Future<void> stop() async {}
}
