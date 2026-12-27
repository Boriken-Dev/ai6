import 'dart:async';
import 'dart:ffi';
import 'dart:io';

import 'package:dbus/dbus.dart';
import 'package:flutter/foundation.dart';

import '../main_view.dart';
import '../windows/app_life.dart';
import '../windows/gtk_windows.dart';
import 'linux_notifier.dart';

/// Linux `org.freedesktop.Notifications` over `package:dbus` and GTK 3 `dart:ffi`.
final class LinuxBus implements NotificationBus {
  LinuxBus({
    this.timeout = const Duration(seconds: 5),
    this.environment,
    bool Function(String path)? socketExists,
    @visibleForTesting DBusClient Function(DBusAddress address)? clientFactory,
  }) : _socketExists = socketExists ?? _defaultSocketExists,
       _clientFactory = clientFactory ?? DBusClient.new;

  static const _notificationsService = 'org.freedesktop.Notifications';
  static const _notificationsPath = '/org/freedesktop/Notifications';

  final Duration timeout;
  final Map<String, String>? environment;
  final bool Function(String path) _socketExists;
  final DBusClient Function(DBusAddress address) _clientFactory;

  DBusClient? _client;
  Future<DBusClient>? _connecting;
  bool _signalsSubscribed = false;
  bool _closed = false;
  final _subs = <StreamSubscription<Object?>>[];
  final _pendingCloses = <Future<void>>[];

  void Function(int id, String token)? _onActivationToken;
  void Function(int id, String actionKey)? _onActionInvoked;
  void Function(int id, int reason)? _onNotificationClosed;
  void Function()? _onServerChanged;

  static bool _defaultSocketExists(String path) =>
      FileStat.statSync(path).type != FileSystemEntityType.notFound;

  String? _sessionBusAddress() {
    final env = environment ?? Platform.environment;
    final address = env['DBUS_SESSION_BUS_ADDRESS'];
    if (address != null && address.isNotEmpty) {
      for (final part in address.split(';')) {
        if (part.isNotEmpty) return part;
      }
    }
    final runtimeDir = env['XDG_RUNTIME_DIR'];
    if (runtimeDir != null && runtimeDir.isNotEmpty) {
      final socket = '$runtimeDir/bus';
      if (_socketExists(socket)) return 'unix:path=$socket';
    }
    return null;
  }

  @override
  String? get unavailable => _sessionBusAddress() == null
      ? 'No D-Bus session bus address or runtime bus socket was found.'
      : null;

  @override
  void watch({
    required void Function(int id, String token) onActivationToken,
    required void Function(int id, String actionKey) onActionInvoked,
    required void Function(int id, int reason) onNotificationClosed,
    required void Function() onServerChanged,
  }) {
    _onActivationToken = onActivationToken;
    _onActionInvoked = onActionInvoked;
    _onNotificationClosed = onNotificationClosed;
    _onServerChanged = onServerChanged;
  }

  // One connection at a time: calls that find none wait for the one being made.
  Future<DBusClient> _ensureConnected() {
    if (_closed) {
      return Future.error(
        const BusFailure('The notification bus has been closed.'),
      );
    }
    if (_client case final existing?) return Future.value(existing);
    return _connecting ??= _connect().whenComplete(() => _connecting = null);
  }

  Future<DBusClient> _connect() async {
    final address = _sessionBusAddress();
    if (address == null) {
      throw const BusFailure(
        'No D-Bus session bus address or runtime bus socket was found.',
      );
    }
    final DBusAddress parsed;
    try {
      parsed = DBusAddress(address);
    } on FormatException catch (error) {
      throw BusFailure('The D-Bus session bus address is invalid: $error.');
    }
    final client = _clientFactory(parsed);
    try {
      await client.ping().timeout(timeout);
    } on TimeoutException {
      unawaited(_closeQuietly(client));
      throw BusFailure(
        'Connecting to the D-Bus session bus timed out after ${timeout.inSeconds} seconds.',
      );
    } on Object catch (error) {
      unawaited(_closeQuietly(client));
      throw BusFailure('Could not connect to the D-Bus session bus: $error.');
    }
    if (_closed) {
      unawaited(_closeQuietly(client));
      throw const BusFailure('The notification bus has been closed.');
    }
    _client = client;
    return client;
  }

  Future<void> _ensureSignals(DBusClient client) async {
    if (_signalsSubscribed) return;
    _signalsSubscribed = true;
    final remote = DBusRemoteObject(
      client,
      name: _notificationsService,
      path: DBusObjectPath(_notificationsPath),
    );
    _subs.addAll([
      client.nameOwnerChanged.listen((event) {
        if (event.name == _notificationsService) {
          _onServerChanged?.call();
        }
      }, onError: (Object _, StackTrace _) {}),
      DBusRemoteObjectSignalStream(
        object: remote,
        interface: _notificationsService,
        name: 'ActivationToken',
      ).listen((signal) {
        if (signal.values.length < 2) return;
        final id = signal.values[0];
        final token = signal.values[1];
        if (id is DBusUint32 && token is DBusString) {
          _onActivationToken?.call(id.value, token.value);
        }
      }, onError: (Object _, StackTrace _) {}),
      DBusRemoteObjectSignalStream(
        object: remote,
        interface: _notificationsService,
        name: 'ActionInvoked',
      ).listen((signal) {
        if (signal.values.length < 2) return;
        final id = signal.values[0];
        final key = signal.values[1];
        if (id is DBusUint32 && key is DBusString) {
          _onActionInvoked?.call(id.value, key.value);
        }
      }, onError: (Object _, StackTrace _) {}),
      DBusRemoteObjectSignalStream(
        object: remote,
        interface: _notificationsService,
        name: 'NotificationClosed',
      ).listen((signal) {
        if (signal.values.length < 2) return;
        final id = signal.values[0];
        final reason = signal.values[1];
        if (id is DBusUint32 && reason is DBusUint32) {
          _onNotificationClosed?.call(id.value, reason.value);
        }
      }, onError: (Object _, StackTrace _) {}),
    ]);
    // Flush the AddMatch rules on dbus-daemon before sending Notify.
    await client.ping().timeout(timeout);
  }

  Future<T> _runCall<T>(Future<T> Function(DBusClient client) call) async {
    final client = await _ensureConnected();
    try {
      return await call(client).timeout(timeout);
    } on TimeoutException {
      _resetConnection();
      throw BusFailure(
        'The D-Bus call timed out after ${timeout.inSeconds} seconds.',
      );
    } on DBusClosedException catch (error) {
      _resetConnection();
      throw BusFailure('The D-Bus session bus closed: $error.');
    } on SocketException catch (error) {
      _resetConnection();
      throw BusFailure('The D-Bus session bus socket failed: $error.');
    } on DBusMethodResponseException catch (error) {
      throw BusFailure('${error.response.errorName}: $error.');
    } on BusFailure {
      rethrow;
    } on Object catch (error) {
      throw BusFailure('The D-Bus call failed: $error.');
    }
  }

  void _resetConnection() {
    _signalsSubscribed = false;
    final subs = _subs.toList();
    _subs.clear();
    for (final sub in subs) {
      unawaited(sub.cancel().catchError((Object _) {}));
    }
    final client = _client;
    _client = null;
    if (client != null) unawaited(_closeQuietly(client));
  }

  static Future<void> _closeQuietly(DBusClient client) async {
    try {
      await client.close();
    } on Object {
      // Ignore socket teardown errors.
    }
  }

  @override
  Future<bool> hasServer() => _runCall((client) async {
    if (await client.nameHasOwner(_notificationsService)) return true;
    final activatable = await client.listActivatableNames();
    return activatable.contains(_notificationsService);
  });

  @override
  Future<Set<String>> capabilities() => _runCall((client) async {
    await _ensureSignals(client);
    final result = await client.callMethod(
      destination: _notificationsService,
      path: DBusObjectPath(_notificationsPath),
      interface: _notificationsService,
      name: 'GetCapabilities',
      replySignature: DBusSignature('as'),
    );
    return result.returnValues[0].asStringArray().toSet();
  });

  @override
  Future<int> notify({
    required String appName,
    required int replacesId,
    required String title,
    required String body,
    required List<String> actions,
    required String? desktopEntry,
    required bool silent,
  }) => _runCall((client) async {
    await _ensureSignals(client);
    final hints = <String, DBusValue>{
      if (desktopEntry != null) 'desktop-entry': DBusString(desktopEntry),
      if (silent) 'suppress-sound': const DBusBoolean(true),
    };
    final result = await client.callMethod(
      destination: _notificationsService,
      path: DBusObjectPath(_notificationsPath),
      interface: _notificationsService,
      name: 'Notify',
      values: [
        DBusString(appName),
        DBusUint32(replacesId),
        const DBusString(''),
        DBusString(title),
        DBusString(body),
        DBusArray.string(actions),
        DBusDict.stringVariant(hints),
        const DBusInt32(-1),
      ],
      replySignature: DBusSignature('u'),
    );
    final id = result.returnValues[0].asUint32();
    if (id == 0) {
      throw const BusFailure('The notification server returned id 0.');
    }
    return id;
  });

  @override
  Future<void> closeNotification(int id) {
    if (_closed) return Future.value();
    final future = () async {
      try {
        // A call that timed out dropped the connection, and what was shown before it is still on the server.
        final client = _client ?? await _ensureConnected();
        await client
            .callMethod(
              destination: _notificationsService,
              path: DBusObjectPath(_notificationsPath),
              interface: _notificationsService,
              name: 'CloseNotification',
              values: [DBusUint32(id)],
              replySignature: DBusSignature(''),
              noAutoStart: true,
            )
            .timeout(timeout);
      } on Object {
        // The server may already have closed or exited.
      }
    }();
    _pendingCloses.add(future);
    unawaited(future.whenComplete(() => _pendingCloses.remove(future)));
    return future;
  }

  @override
  void bringToFront({String? activationToken}) {
    if (appLife.main case final main?) {
      unawaited(main.raise(token: activationToken));
      return;
    }
    if (PlatformDispatcher.instance.engineId == null) return;
    final gtk = GtkWindows.load();
    // GTK may be called on the thread of its main loop alone, and a runner can keep Dart on another.
    if (gtk == null || !gtk.onMainThread) return;
    final window = mainViewWindow<Pointer<Void>>(gtk.windowForView);
    if (window == null) return;
    if (activationToken != null && activationToken.isNotEmpty) {
      gtk.setStartupNotificationId(window, activationToken);
    }
    gtk.presentWithTime(window, gtk.presentTime(window));
  }

  @override
  Future<void> close() async {
    if (_closed) return;
    _closed = true;
    final pending = _pendingCloses.toList();
    if (pending.isNotEmpty) {
      try {
        await Future.wait(pending).timeout(timeout);
      } on Object {
        // Proceed with socket teardown after timeout or failure.
      }
    }
    for (final sub in _subs) {
      try {
        await sub.cancel();
      } on Object {
        // Ignore cancel errors if the socket already closed.
      }
    }
    _subs.clear();
    _signalsSubscribed = false;
    final client = _client;
    _client = null;
    if (client != null) await _closeQuietly(client);
  }
}
