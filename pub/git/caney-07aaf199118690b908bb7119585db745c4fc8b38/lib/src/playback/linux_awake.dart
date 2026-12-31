import 'dart:async';
import 'dart:io';

import 'package:dbus/dbus.dart';
import 'package:flutter/foundation.dart';

import '../session_bus.dart';
import 'keep_awake_system.dart';

/// What is asked of `org.freedesktop.ScreenSaver`. An inhibition ends with the connection that made it.
abstract interface class ScreenSaverBus {
  /// `Inhibit`, answered with its cookie.
  Future<int> inhibit(String application, String why);

  /// `UnInhibit`.
  Future<void> unInhibit(int cookie);

  /// Says when the service is no longer the one that was asked: what it was asked ended with it.
  Stream<void> get gone;

  /// Ends the connection.
  Future<void> close();
}

/// One inhibition for each hold, over one connection that lives while any hold does.
final class LinuxAwake implements AwakeSystem {
  LinuxAwake([this._open, this._environment, this._socketExists]);

  final Future<ScreenSaverBus> Function()? _open;
  final Map<String, String>? _environment;
  final bool Function(String path)? _socketExists;

  /// How long `Inhibit` is waited for before a hold is taken as not made.
  Duration patience = _patience;
  Future<ScreenSaverBus>? _bus;
  int _holds = 0;

  @override
  bool get available => _open != null || _address != null;

  String? get _address => sessionBusAddress(
    _environment ?? Platform.environment,
    socketExists: _socketExists ?? socketThere,
  );

  @override
  AwakeGrip grip(String why, ValueChanged<bool> tell) {
    _holds++;
    final held = _Inhibition(this);
    held.asked = held.ask(why, tell);
    return held;
  }

  Future<ScreenSaverBus> _connection() =>
      _bus ??= (_open ?? () async => openScreenSaverBus(_address!))();

  Future<void> _done() async {
    if (--_holds > 0) return;
    final bus = _bus;
    _bus = null;
    try {
      await (await bus)?.close();
    } on Object {
      // It never opened, or is gone already.
    }
  }
}

final class _Inhibition implements AwakeGrip {
  _Inhibition(this._system);

  final LinuxAwake _system;
  late final Future<void> asked;
  ScreenSaverBus? _bus;
  int? _cookie;
  StreamSubscription<void>? _gone;
  bool _lost = false;
  bool _released = false;

  Future<void> ask(String why, ValueChanged<bool> tell) async {
    final connecting = _system._connection();
    try {
      final bus = _bus = await connecting;
      _gone = bus.gone.listen((_) {
        // What was inhibited ended with the service, and there is no cookie to give back.
        _lost = true;
        _cookie = null;
        if (!_released) tell(false);
      }, onError: (Object _) {});
      final answer = bus.inhibit(
        Platform.resolvedExecutable.split(Platform.pathSeparator).last,
        why,
      );
      final int cookie;
      try {
        cookie = await answer.timeout(_system.patience);
      } on TimeoutException {
        // Given back when it comes: a hold that says it is not active holds nothing.
        unawaited(answer.then(bus.unInhibit).catchError((Object _) {}));
        rethrow;
      }
      if (_lost) return;
      _cookie = cookie;
      if (!_released) tell(true);
    } on Object {
      // No bus, no such service, or a refusal: the hold is not active. A connection that never opened is tried again.
      if (_bus == null && identical(_system._bus, connecting)) {
        _system._bus = null;
      }
    }
  }

  @override
  void release() {
    _released = true;
    unawaited(_letGo());
  }

  Future<void> _letGo() async {
    // A cookie on its way is waited for, to be given back.
    await asked;
    unawaited(_gone?.cancel());
    final cookie = _cookie;
    if (cookie != null) {
      try {
        await _bus!.unInhibit(cookie);
      } on Object {
        // The closing of the connection ends it too.
      }
    }
    await _system._done();
  }
}

const _patience = Duration(seconds: 3);
const _service = 'org.freedesktop.ScreenSaver';

/// The screen saver of the bus at [address], which has answered: `DBusClient` connects at its first call and keeps the error of
/// a failed one for good.
Future<ScreenSaverBus> openScreenSaverBus(
  String address, {
  Duration patience = _patience,
}) async {
  final client = DBusClient(DBusAddress(address));
  try {
    await client.ping().timeout(patience);
  } on Object {
    unawaited(client.close().timeout(patience).catchError((Object _) {}));
    rethrow;
  }
  return _Bus(client);
}

final class _Bus implements ScreenSaverBus {
  _Bus(this._client);

  final DBusClient _client;

  Future<DBusMethodSuccessResponse> _call(
    String member,
    List<DBusValue> values,
  ) => _client.callMethod(
    destination: _service,
    path: DBusObjectPath('/org/freedesktop/ScreenSaver'),
    interface: _service,
    name: member,
    values: values,
  );

  @override
  Future<int> inhibit(String application, String why) async {
    final answer = await _call('Inhibit', [
      DBusString(application),
      DBusString(why),
    ]);
    return (answer.returnValues.single as DBusUint32).value;
  }

  @override
  Future<void> unInhibit(int cookie) =>
      _call('UnInhibit', [DBusUint32(cookie)]).timeout(_patience);

  @override
  Stream<void> get gone => _client.nameOwnerChanged.where(
    (change) => change.name == _service && change.oldOwner != null,
  );

  @override
  Future<void> close() => _client.close().timeout(_patience);
}
