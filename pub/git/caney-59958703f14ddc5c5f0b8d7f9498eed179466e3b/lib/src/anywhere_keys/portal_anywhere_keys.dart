import 'dart:async';
import 'dart:convert';
import 'dart:ffi';

import 'package:dbus/dbus.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart' show SingleActivator;

import '../presence/linux_person_calls.dart' show closeBus, openBus;
import '../shell/anywhere_key.dart';
import 'anywhere_system.dart';

const _portal = 'org.freedesktop.portal.Desktop';
const _path = '/org/freedesktop/portal/desktop';
const _shortcuts = 'org.freedesktop.portal.GlobalShortcuts';
const _registry = 'org.freedesktop.host.portal.Registry';
const _request = 'org.freedesktop.portal.Request';
const _session = 'org.freedesktop.portal.Session';

const _startPatience = Duration(seconds: 5),
    _callPatience = Duration(seconds: 3);

final _named = {
  LogicalKeyboardKey.enter: 'Return',
  LogicalKeyboardKey.backspace: 'BackSpace',
  LogicalKeyboardKey.delete: 'Delete',
  LogicalKeyboardKey.space: 'space',
  LogicalKeyboardKey.home: 'Home',
  LogicalKeyboardKey.end: 'End',
  LogicalKeyboardKey.pageUp: 'Page_Up',
  LogicalKeyboardKey.pageDown: 'Page_Down',
  LogicalKeyboardKey.arrowUp: 'Up',
  LogicalKeyboardKey.arrowDown: 'Down',
  LogicalKeyboardKey.arrowLeft: 'Left',
  LogicalKeyboardKey.arrowRight: 'Right',
  LogicalKeyboardKey.comma: 'comma',
  LogicalKeyboardKey.period: 'period',
  LogicalKeyboardKey.slash: 'slash',
  LogicalKeyboardKey.backquote: 'grave',
  LogicalKeyboardKey.equal: 'equal',
  LogicalKeyboardKey.minus: 'minus',
};

/// [keys] as the shortcuts specification of freedesktop.org writes them: `CTRL+ALT+k`.
String portalTrigger(SingleActivator keys) {
  final label = keys.trigger.keyLabel;
  return [
    if (keys.control) 'CTRL',
    if (keys.alt) 'ALT',
    if (keys.shift) 'SHIFT',
    if (keys.meta) 'LOGO',
    _named[keys.trigger] ?? (label.length == 1 ? label.toLowerCase() : label),
  ].join('+');
}

/// The id a GTK app gave itself, which its `.desktop` file is named by.
String? gtkAppId() {
  try {
    final process = DynamicLibrary.process();
    final app = process
        .lookupFunction<Pointer<Void> Function(), Pointer<Void> Function()>(
          'g_application_get_default',
        )();
    if (app == nullptr) return null;
    final id = process
        .lookupFunction<
          Pointer<Uint8> Function(Pointer<Void>),
          Pointer<Uint8> Function(Pointer<Void>)
        >('g_application_get_application_id')(app);
    if (id == nullptr) return null;
    var length = 0;
    while (id[length] != 0) {
      length++;
    }
    return utf8.decode(id.asTypedList(length));
  } on ArgumentError {
    return null;
  }
}

/// The GlobalShortcuts portal, which asks the person and may give other keys than were asked for. A session of it takes its shortcuts once, so
/// others are asked for in a new one; the desktop knows them by their ids and does not ask about them again.
///
/// An app that starts as the person signs in may be there before the portal is: as long as there are keys to have, its name on the bus is
/// listened for, and one that comes is asked.
final class PortalAnywhereKeys implements AnywhereSystem {
  PortalAnywhereKeys({
    Future<DBusClient> Function()? connect,
    this.appId = gtkAppId,
    this.quick = const Duration(seconds: 1),
  }) : _connect = connect ?? (() => openBus(system: false));

  final Future<DBusClient> Function() _connect;
  final String? Function() appId;

  /// How long the desktop may take before it is said that the person is asked.
  final Duration quick;

  AnywhereHost? _host;
  DBusClient? _client;
  List<StreamSubscription<Object?>> _subscriptions = const [];
  DBusObjectPath? _bound;

  // The portal's own name on the bus: what others say in its place is not heard. Null while it is not there.
  String? _owner;

  // While it is looked for, whoever took its name meanwhile.
  bool _seeking = false;
  String? _came;
  List<AnywhereWish> _wishes = const [];
  Map<String, AnywhereKey> _answers = const {};
  int _serial = 0;

  // Counted up with every session: what one before it still says is dropped.
  int _turn = 0;
  Future<Map<String, AnywhereKey>>? _round;

  @override
  Future<Map<String, AnywhereKey>> set(
    List<AnywhereWish> wishes,
    AnywhereHost host,
  ) async {
    _host = host;
    // Asked again for the same, the person would be asked again.
    if (_bound != null && _isSame(wishes, _wishes)) return _answers;
    if (wishes.isEmpty) {
      await stop();
      return const {};
    }
    _wishes = wishes;
    return _ask(wishes);
  }

  /// Answers what the last round says, where a portal that came meanwhile was asked in another.
  Future<Map<String, AnywhereKey>> _ask(List<AnywhereWish> wishes) async {
    var round = _round = _askOnce(wishes);
    while (true) {
      final answers = await round;
      final last = _round;
      if (last == null || last == round) return answers;
      round = last;
    }
  }

  Future<Map<String, AnywhereKey>> _askOnce(List<AnywhereWish> wishes) async {
    await _forget();
    final turn = _turn;
    try {
      final client = _client ??= await _open();
      if (_owner == null) await _seek(client);
      // Asked for others meanwhile, or for these by a portal that came.
      if (turn != _turn) return const {};
      if (_owner == null) return _all(AnywhereKeyState.notHere);
      final binding = _bind(client, wishes);
      final answers = await binding.timeout(
        quick,
        onTimeout: () {
          unawaited(_later(binding, turn));
          return _all(AnywhereKeyState.waiting);
        },
      );
      if (turn == _turn) _answers = answers;
      return answers;
    } on Object {
      // No bus, or a portal that has no such keys.
      if (turn == _turn) await _forget();
      return _all(AnywhereKeyState.notHere);
    }
  }

  static bool _isSame(List<AnywhereWish> a, List<AnywhereWish> b) =>
      a.length == b.length &&
      [
        for (final (at, wish) in a.indexed)
          wish.id == b[at].id &&
              portalTrigger(wish.keys) == portalTrigger(b[at].keys),
      ].every((same) => same);

  Map<String, AnywhereKey> _all(AnywhereKeyState state) => {
    for (final wish in _wishes) wish.id: AnywhereKey(state),
  };

  Future<void> _later(
    Future<Map<String, AnywhereKey>> binding,
    int turn,
  ) async {
    Map<String, AnywhereKey> answers;
    try {
      answers = await binding;
    } on Object {
      answers = _all(AnywhereKeyState.notHere);
    }
    if (turn == _turn) _tell(answers);
  }

  void _tell(Map<String, AnywhereKey> answers) {
    _answers = answers;
    answers.forEach((id, key) => _host?.changed(id, key));
  }

  Future<DBusClient> _open() async {
    final client = await _connect();
    void ignored(Object _, StackTrace _) {}
    Stream<DBusSignal> signals(String interface, String name) =>
        DBusSignalStream(
          client,
          interface: interface,
          name: name,
        ).where((signal) => signal.sender == _owner);
    _subscriptions = [
      signals(_shortcuts, 'Activated').listen((signal) {
        if (signal.values
            case [
              DBusObjectPath(value: final session),
              DBusString(value: final id),
              _,
              final DBusDict options,
              ...,
            ]
            when session == _bound?.value) {
          final token = options.asStringVariantDict()['activation_token'];
          _host?.pressed(id, token: token is DBusString ? token.value : null);
        }
      }, onError: ignored),
      signals(_shortcuts, 'ShortcutsChanged').listen((signal) {
        if (signal.values
            case [DBusObjectPath(value: final session), final DBusArray now]
            when session == _bound?.value) {
          _tell(_read(now));
        }
      }, onError: ignored),
      signals(_session, 'Closed').listen((signal) {
        if (signal.path.value != _bound?.value) return;
        _bound = null;
        _tell(_all(AnywhereKeyState.refused));
      }, onError: ignored),
      client.nameOwnerChanged.where((event) => event.name == _portal).listen((
        event,
      ) {
        _came = event.newOwner;
        if (!_seeking && _came != _owner) unawaited(_anew());
      }, onError: ignored),
    ];
    return client;
  }

  /// Finds the portal, and says to it which app this is.
  Future<void> _seek(DBusClient client) async {
    _seeking = true;
    _came = null;
    try {
      try {
        // It may not run before somebody needs it.
        await client
            .callMethod(
              destination: 'org.freedesktop.DBus',
              path: DBusObjectPath('/org/freedesktop/DBus'),
              interface: 'org.freedesktop.DBus',
              name: 'StartServiceByName',
              values: [const DBusString(_portal), const DBusUint32(0)],
            )
            .timeout(_startPatience);
      } on Object {
        // None to start, or it takes longer than that: its name says when it is there.
      }
      final owner = await client.getNameOwner(_portal).timeout(_callPatience);
      if (client != _client) return;
      _owner = owner ?? _came;
    } finally {
      _seeking = false;
    }
    if (_owner == null) return;
    final id = appId();
    if (id != null) {
      try {
        // Before anything else is asked of the portal: it knows an app that was not started by the desktop by no other way.
        await _call(client, _registry, 'Register', [
          DBusString(id),
          DBusDict.stringVariant(const {}),
        ]);
      } on DBusMethodResponseException {
        // An older portal, a sandbox, which says it by itself, or no `.desktop` file of that name.
      }
    }
  }

  // The portal is there now, or another one is, which has nothing of the session before; or it is gone.
  Future<void> _anew() async {
    final wishes = _wishes;
    if (wishes.isEmpty) return;
    _bound = null;
    _owner = null;
    final answers = await _ask(wishes);
    if (identical(wishes, _wishes)) _tell(answers);
  }

  Future<DBusMethodSuccessResponse> _call(
    DBusClient client,
    String interface,
    String name,
    List<DBusValue> values,
  ) => client
      .callMethod(
        destination: _portal,
        path: DBusObjectPath(_path),
        interface: interface,
        name: name,
        values: values,
      )
      .timeout(_callPatience);

  /// Calls a method that answers by a signal, which may take until the person has decided.
  Future<(int, Map<String, DBusValue>)> _decided(
    DBusClient client,
    String name,
    List<DBusValue> Function(DBusDict options) values, {
    Map<String, DBusValue> more = const {},
  }) async {
    final token = 'caney_${identityHashCode(this)}_${++_serial}';
    final sender = client.uniqueName.substring(1).replaceAll('.', '_');
    final path = '$_path/request/$sender/$token';
    final answer = Completer<(int, Map<String, DBusValue>)>();
    final hears =
        DBusSignalStream(
          client,
          interface: _request,
          name: 'Response',
          path: DBusObjectPath(path),
        ).where((signal) => signal.sender == _owner).listen((signal) {
          if (signal.values
              case [DBusUint32(value: final code), final DBusDict results]
              when !answer.isCompleted) {
            answer.complete((code, results.asStringVariantDict()));
          }
        }, onError: (Object _, StackTrace _) {});
    try {
      await _call(
        client,
        _shortcuts,
        name,
        values(
          DBusDict.stringVariant({'handle_token': DBusString(token), ...more}),
        ),
      );
      return await answer.future;
    } finally {
      unawaited(hears.cancel().catchError((Object _) {}));
    }
  }

  Future<Map<String, AnywhereKey>> _bind(
    DBusClient client,
    List<AnywhereWish> wishes,
  ) async {
    final turn = _turn;
    final (made, session) = await _decided(
      client,
      'CreateSession',
      (options) => [options],
      more: {'session_handle_token': DBusString('caney_${++_serial}')},
    ).timeout(_callPatience);
    // A string in the portal's own answer, though it is a path.
    final handle = switch (session['session_handle']) {
      DBusString(:final value) => DBusObjectPath(value),
      _ => null,
    };
    if (made != 0 || handle == null) throw StateError('No session.');
    if (turn != _turn) {
      unawaited(_close(client, handle));
      return const {};
    }
    _bound = handle;
    final (code, results) = await _decided(
      client,
      'BindShortcuts',
      (options) => [
        handle,
        DBusArray(DBusSignature('(sa{sv})'), [
          for (final wish in wishes)
            DBusStruct([
              DBusString(wish.id),
              DBusDict.stringVariant({
                'description': DBusString(wish.what),
                'preferred_trigger': DBusString(portalTrigger(wish.keys)),
              }),
            ]),
        ]),
        const DBusString(''),
        options,
      ],
    );
    return code == 0 && results['shortcuts'] is DBusArray
        ? _read(results['shortcuts']! as DBusArray)
        : {
            for (final wish in wishes)
              wish.id: const AnywhereKey(AnywhereKeyState.refused),
          };
  }

  // One with no keys is one the person took them from, or whose keys something else has.
  Map<String, AnywhereKey> _read(DBusArray shortcuts) {
    final shown = {
      for (final each in shortcuts.children)
        if (each case DBusStruct(
          children: [DBusString(value: final id), final DBusDict about],
        ))
          id: switch (about.asStringVariantDict()['trigger_description']) {
            DBusString(:final value) => value,
            _ => '',
          },
    };
    return {
      for (final wish in _wishes)
        wish.id: switch (shown[wish.id]) {
          null || '' => const AnywhereKey(AnywhereKeyState.refused),
          final keys => AnywhereKey(AnywhereKeyState.on, chosen: keys),
        },
    };
  }

  Future<void> _close(DBusClient client, DBusObjectPath session) async {
    try {
      await client
          .callMethod(
            destination: _portal,
            path: session,
            interface: _session,
            name: 'Close',
          )
          .timeout(_callPatience);
    } on Object {
      // Closed by the portal itself, which may be gone.
    }
  }

  Future<void> _forget() async {
    _turn++;
    final session = _bound, client = _client;
    _bound = null;
    _answers = const {};
    if (session != null && client != null) await _close(client, session);
  }

  @override
  Future<void> stop() async {
    _wishes = const [];
    _round = null;
    await _forget();
    final client = _client;
    _client = null;
    _owner = null;
    for (final subscription in _subscriptions) {
      unawaited(subscription.cancel().catchError((Object _) {}));
    }
    _subscriptions = const [];
    if (client != null) await closeBus(client);
  }
}
