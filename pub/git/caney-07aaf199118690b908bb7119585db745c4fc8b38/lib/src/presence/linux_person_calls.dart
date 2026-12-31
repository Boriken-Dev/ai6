import 'dart:async';
import 'dart:convert';
import 'dart:ffi';
import 'dart:io';

import 'package:dbus/dbus.dart';

import 'linux_person.dart';

const _patience = Duration(seconds: 3);

/// [OpenPersonBus] over `package:dbus`.
Future<PersonBus> openPersonBus({required bool system}) async =>
    _Bus(await openBus(system: system));

/// A connection of its own to the person's bus or the system's, once it answers.
Future<DBusClient> openBus({required bool system}) async {
  final environment = Platform.environment;
  final runtime = environment['XDG_RUNTIME_DIR'];
  final address = system
      ? environment['DBUS_SYSTEM_BUS_ADDRESS'] ??
            'unix:path=/var/run/dbus/system_bus_socket'
      : environment['DBUS_SESSION_BUS_ADDRESS'] ??
            (runtime == null ? null : 'unix:path=$runtime/bus');
  if (address == null) throw StateError('No D-Bus session bus.');
  // Of several addresses the first.
  final client = DBusClient(DBusAddress(address.split(';').first));
  try {
    await client.ping().timeout(_patience);
  } on Object {
    unawaited(closeBus(client));
    rethrow;
  }
  return client;
}

Future<void> closeBus(DBusClient client) async {
  try {
    await client.close().timeout(_patience);
  } on Object {
    // The socket may be closed already.
  }
}

final class _Bus implements PersonBus {
  _Bus(this._client);

  final DBusClient _client;

  @override
  Future<Object?> call(
    String service,
    String path,
    String member, {
    String? interface,
    List<String> arguments = const [],
  }) async {
    final answer = await _client
        .callMethod(
          destination: service,
          path: DBusObjectPath(path),
          interface: interface ?? service,
          name: member,
          values: [for (final each in arguments) DBusString(each)],
          // Nothing is started to be asked.
          noAutoStart: true,
        )
        .timeout(_patience);
    return _plain(answer.returnValues.first);
  }

  @override
  Future<bool> owned(String service) =>
      _client.nameHasOwner(service).timeout(_patience);

  @override
  void onSignal(
    String service,
    String member,
    void Function(String path, List<Object?> values) told, {
    String? interface,
  }) =>
      DBusSignalStream(
        _client,
        sender: service,
        interface: interface ?? service,
        name: member,
      ).listen(
        (signal) => told(signal.path.value, [
          for (final it in signal.values) _plain(it),
        ]),
        onError: (Object _) {},
      );

  @override
  void onGone(String service, void Function() told) =>
      _client.nameOwnerChanged.listen((change) {
        if (change.name == service && change.newOwner == null) told();
      }, onError: (Object _) {});

  @override
  Future<void> settled() => _client.ping().timeout(_patience);

  @override
  Future<void> close() => closeBus(_client);
}

// `toNative` leaves the values of a dictionary of variants as they are on the bus.
Object? _plain(DBusValue value) => switch (value) {
  DBusVariant(:final value) => _plain(value),
  DBusObjectPath(:final value) => value,
  DBusDict(:final children) => {
    for (final MapEntry(:key, :value) in children.entries)
      _plain(key): _plain(value),
  },
  _ => value.toNative(),
};

// XScreenSaverInfo of X11/extensions/scrnsaver.h.
final class _SaverInfo extends Struct {
  @UnsignedLong()
  external int window;
  @Int()
  external int state;
  @Int()
  external int kind;
  @UnsignedLong()
  external int tilOrSince;
  @UnsignedLong()
  external int idle;
  @UnsignedLong()
  external int eventMask;
}

typedef _Ptr = Pointer<Void>;

typedef _SaverCalls = ({
  _Ptr Function(Pointer<Uint8> name) open,
  int Function(_Ptr display) close,
  int Function(_Ptr display) root,
  int Function(_Ptr display, Pointer<Int> event, Pointer<Int> error) there,
  Pointer<_SaverInfo> Function() info,
  int Function(_Ptr display, int window, Pointer<_SaverInfo> info) query,
  int Function(_Ptr memory) free,
  _Ptr Function(int bytes) allocate,
  void Function(_Ptr memory) release,
});

final _SaverCalls? _saver = () {
  try {
    final x11 = DynamicLibrary.open('libX11.so.6');
    final saver = DynamicLibrary.open('libXss.so.1');
    final process = DynamicLibrary.process();
    return (
      open: x11
          .lookupFunction<
            _Ptr Function(Pointer<Uint8>),
            _Ptr Function(Pointer<Uint8>)
          >('XOpenDisplay'),
      close: x11.lookupFunction<Int Function(_Ptr), int Function(_Ptr)>(
        'XCloseDisplay',
      ),
      root: x11.lookupFunction<UnsignedLong Function(_Ptr), int Function(_Ptr)>(
        'XDefaultRootWindow',
      ),
      there: saver
          .lookupFunction<
            Int Function(_Ptr, Pointer<Int>, Pointer<Int>),
            int Function(_Ptr, Pointer<Int>, Pointer<Int>)
          >('XScreenSaverQueryExtension'),
      info: saver
          .lookupFunction<
            Pointer<_SaverInfo> Function(),
            Pointer<_SaverInfo> Function()
          >('XScreenSaverAllocInfo'),
      query: saver
          .lookupFunction<
            Int Function(_Ptr, UnsignedLong, Pointer<_SaverInfo>),
            int Function(_Ptr, int, Pointer<_SaverInfo>)
          >('XScreenSaverQueryInfo'),
      free: x11.lookupFunction<Int Function(_Ptr), int Function(_Ptr)>('XFree'),
      allocate: process.lookupFunction<_Ptr Function(Size), _Ptr Function(int)>(
        'malloc',
      ),
      release: process.lookupFunction<Void Function(_Ptr), void Function(_Ptr)>(
        'free',
      ),
    );
  } on ArgumentError {
    return null;
  }
}();

/// `XScreenSaverQueryInfo` over a connection of its own, open only for the question. Not on Wayland, whose X server hears the keys of X11's
/// windows alone.
final class X11Idle implements X11Count {
  @override
  Duration? get untouchedFor {
    final environment = Platform.environment;
    final name = environment['DISPLAY'] ?? '';
    if (name.isEmpty ||
        (environment['WAYLAND_DISPLAY'] ?? '').isNotEmpty ||
        environment['XDG_SESSION_TYPE'] == 'wayland') {
      return null;
    }
    final calls = _saver;
    if (calls == null) return null;
    final bytes = utf8.encode(name);
    final memory = calls.allocate(bytes.length + 1 + 16);
    if (memory == nullptr) return null;
    final numbers = memory.cast<Int>();
    final text = Pointer<Uint8>.fromAddress(memory.address + 16);
    text.asTypedList(bytes.length + 1)
      ..setAll(0, bytes)
      ..[bytes.length] = 0;
    try {
      final display = calls.open(text);
      if (display == nullptr) return null;
      try {
        if (calls.there(display, numbers, numbers + 1) == 0) return null;
        final info = calls.info();
        if (info == nullptr) return null;
        try {
          return calls.query(display, calls.root(display), info) == 0
              ? null
              : Duration(milliseconds: info.ref.idle);
        } finally {
          calls.free(info.cast());
        }
      } finally {
        calls.close(display);
      }
    } finally {
      calls.release(memory);
    }
  }
}
