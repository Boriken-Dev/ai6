import 'dart:async';

import 'app_touches.dart';
import 'person_here.dart';
import 'system_person.dart';

/// One D-Bus connection, as [LinuxPerson] uses it: `package:dbus` in an app, a stand-in in tests. A call that fails throws.
abstract interface class PersonBus {
  /// The first value of the answer, as Dart's own.
  Future<Object?> call(
    String service,
    String path,
    String member, {
    String? interface,
    List<String> arguments = const [],
  });

  Future<bool> owned(String service);

  /// Calls [told] with the values of each signal [member] of [service], from any object of it.
  void onSignal(
    String service,
    String member,
    void Function(String path, List<Object?> values) told, {
    String? interface,
  });

  /// Calls [told] as the program that owned [service] is gone.
  void onGone(String service, void Function() told);

  /// Completes once what was asked for before is in force.
  Future<void> settled();

  Future<void> close();
}

/// Connects to the system's bus or the session's; throws where there is none.
typedef OpenPersonBus = Future<PersonBus> Function({required bool system});

/// The X server's own count, asked anew each time.
abstract interface class X11Count {
  /// Null where the session is not X11's, or its server does not count.
  Duration? get untouchedFor;
}

const _login = 'org.freedesktop.login1';
const _loginPath = '/org/freedesktop/login1';
const _sessionInterface = 'org.freedesktop.login1.Session';
const _properties = 'org.freedesktop.DBus.Properties';
const _mutter = 'org.gnome.Mutter.IdleMonitor';

/// The services of a desktop whose name is their interface's too, and where each is.
const _savers = {
  'org.freedesktop.ScreenSaver': '/org/freedesktop/ScreenSaver',
  'org.gnome.ScreenSaver': '/org/gnome/ScreenSaver',
};

/// Linux: a lock and a sleep from logind, a lock from the desktop's screen saver too, since not every desktop tells logind; how long
/// nobody touched it from GNOME's compositor or the X server. A Wayland compositor's `ext-idle-notify-v1` is not used: it says nobody is
/// away while a film plays.
final class LinuxPerson implements PersonSystem {
  LinuxPerson({
    required this.open,
    required this.x11,
    required this.touches,
    this.pause = pauseAfter,
    this.check = const Duration(minutes: 1),
  });

  final OpenPersonBus open;
  final X11Count x11;
  final AppTouches touches;

  /// Before a bus that is gone is connected to again, and how often one that is heard is asked whether it still is there.
  final Duration Function(int failures) pause;
  final Duration check;

  // While the system is listened to.
  _Line? _systemLine, _sessionLine;
  // What says that the screen is locked, of this round of listening.
  var _locks = <String>{};

  // [ask] on the connection that is held, else on one of its own; null where there is none, or it failed. A line that has no bus is
  // connected again after its own pauses, never for a question.
  Future<T?> _on<T>(
    _Line? held, {
    required bool system,
    required Future<T> Function(PersonBus bus) ask,
  }) async {
    if (held != null) {
      await held._looking;
      for (var tries = 0; tries < 2; tries++) {
        final bus = held.bus;
        if (bus == null) break;
        try {
          return await ask(bus);
        } on Object {
          // It connects anew where the bus is gone.
          await held.look();
        }
      }
      if (!held.ended) return null;
    }
    PersonBus? own;
    try {
      return await ask(own = await open(system: system));
    } on Object {
      return null;
    } finally {
      await own?.close();
    }
  }

  Future<bool> _tells(
    _Line? line, {
    required bool system,
    required Iterable<String> services,
  }) async =>
      await _on(
        line,
        system: system,
        ask: (bus) async {
          for (final service in services) {
            if (await bus.owned(service)) return true;
          }
          return false;
        },
      ) ??
      false;

  @override
  Future<PersonHereReach> reach() async {
    final system = _systemLine, session = _sessionLine;
    final sleep = await _tells(system, system: true, services: const [_login]);
    final lock = await _tells(session, system: false, services: _savers.keys);
    final mutter = await _on(
      session,
      system: false,
      ask: (bus) => bus.owned(_mutter),
    );
    return PersonHereReach(
      idle: (mutter ?? false) || x11.untouchedFor != null
          ? IdleReach.computer
          : IdleReach.app,
      // A lock logind knows of is told as well, but no compositor says whether it will tell logind.
      lock: _locks.isNotEmpty || lock,
      sleep: sleep,
    );
  }

  @override
  Future<Duration?> untouchedFor() async {
    touches.keep();
    final answer = await _on(
      _sessionLine,
      system: false,
      ask: (bus) async {
        if (!await bus.owned(_mutter)) return (there: false, time: null);
        try {
          final time = await bus.call(
            _mutter,
            '/org/gnome/Mutter/IdleMonitor/Core',
            'GetIdletime',
          );
          return (there: true, time: time);
        } on Object {
          return (there: true, time: null);
        }
      },
    );
    // One that is there and failed cannot tell: the app's own touches would say too much.
    if (answer != null && answer.there) {
      final time = answer.time;
      return time is int ? Duration(milliseconds: time) : null;
    }
    return x11.untouchedFor ?? touches.untouchedFor;
  }

  @override
  Future<void> listen(void Function(PersonEvent event) tell) async {
    final locks = _locks = {};
    void lock(String by, bool on) {
      final before = locks.isNotEmpty;
      on ? locks.add(by) : locks.remove(by);
      if (locks.isNotEmpty == before) return;
      tell(before ? PersonEvent.unlocked : PersonEvent.locked);
    }

    final lines = [
      _systemLine = _Line(
        this,
        system: true,
        hear: (bus) => _hearLogin(bus, tell, lock),
      ),
      _sessionLine = _Line(
        this,
        system: false,
        hear: (bus) => _hearSavers(bus, lock),
      ),
    ];
    await Future.wait([for (final line in lines) line.look()]);
  }

  Future<void> _hearLogin(
    PersonBus bus,
    void Function(PersonEvent event) tell,
    void Function(String by, bool on) lock,
  ) async {
    bus.onSignal(_login, 'PrepareForSleep', (_, values) {
      if (values case [final bool begins]) {
        tell(begins ? PersonEvent.sleeping : PersonEvent.woke);
      }
    }, interface: '$_login.Manager');
    await bus.settled();
    try {
      // `auto` is the caller's session, or the one of the person's display for a program their service manager started. Signals name
      // the session itself.
      final id = await bus.call(
        _login,
        '$_loginPath/session/auto',
        'Get',
        interface: _properties,
        arguments: [_sessionInterface, 'Id'],
      );
      final session = await bus.call(
        _login,
        _loginPath,
        'GetSession',
        interface: '$_login.Manager',
        arguments: [id! as String],
      );
      bus.onSignal(_login, 'PropertiesChanged', (path, values) {
        if (path != session) return;
        if (values case [_sessionInterface, final Map<Object?, Object?> it, ...]
            when it['LockedHint'] is bool) {
          lock(_login, it['LockedHint']! as bool);
        }
      }, interface: _properties);
      await bus.settled();
      final locked = await bus.call(
        _login,
        session! as String,
        'Get',
        interface: _properties,
        arguments: [_sessionInterface, 'LockedHint'],
      );
      lock(_login, locked == true);
    } on Object {
      // No logind, or no session of its: a sleep is heard all the same.
    }
  }

  Future<void> _hearSavers(
    PersonBus bus,
    void Function(String by, bool on) lock,
  ) async {
    for (final name in _savers.keys) {
      bus
        ..onSignal(name, 'ActiveChanged', (_, values) {
          if (values case [final bool active]) lock(name, active);
        })
        ..onGone(name, () => lock(name, false));
    }
    await bus.settled();
    for (final MapEntry(key: name, value: path) in _savers.entries) {
      final there = await bus.owned(name);
      try {
        lock(name, there && await bus.call(name, path, 'GetActive') == true);
      } on Object {
        // GNOME's stand-in of the first has no such call.
      }
    }
  }

  @override
  Future<void> stop() async {
    final lines = [?_systemLine, ?_sessionLine];
    _systemLine = _sessionLine = null;
    _locks = {};
    await Future.wait([for (final line in lines) line.end()]);
  }
}

/// One bus that is listened to: connected to again, after longer and longer, once it is gone. What was told as it went holds until the
/// new connection has asked how it is now.
final class _Line {
  _Line(this._person, {required this.system, required this.hear});

  final LinuxPerson _person;
  final bool system;
  final Future<void> Function(PersonBus bus) hear;

  /// Null while there is none, or none that is heard yet.
  PersonBus? bus;
  Future<void>? _looking;
  Timer? _next;
  int _failures = 0;
  bool _ended = false;

  /// Whether nobody listens any more: a question then has a connection of its own.
  bool get ended => _ended;

  /// Asks the bus whether it is there, and connects where it is not.
  Future<void> look() => _looking ??= _look().whenComplete(() {
    _looking = null;
  });

  Future<void> _look() async {
    if (_ended) return;
    _next?.cancel();
    final had = bus;
    if (had != null) {
      try {
        await had.settled();
        return _again(_person.check);
      } on Object {
        bus = null;
        await had.close();
      }
    }
    PersonBus? made;
    try {
      made = await _person.open(system: system);
      await hear(made);
      bus = made;
      _failures = 0;
      _again(_person.check);
    } on Object {
      await made?.close();
      _again(_person.pause(++_failures));
    }
  }

  void _again(Duration time) {
    if (!_ended) _next = Timer(time, () => unawaited(look()));
  }

  Future<void> end() async {
    _ended = true;
    await _looking;
    _next?.cancel();
    final last = bus;
    bus = null;
    await last?.close();
  }
}
