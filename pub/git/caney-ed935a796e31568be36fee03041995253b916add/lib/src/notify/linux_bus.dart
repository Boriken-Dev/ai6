import 'dart:async';
import 'dart:convert';
import 'dart:ffi';
import 'dart:io';

import 'package:dbus/dbus.dart';
import 'package:flutter/foundation.dart';

import '../main_view.dart';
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
    if (PlatformDispatcher.instance.engineId == null) return;
    final gtk = _Gtk3.load();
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

final class _GList extends Struct {
  external Pointer<Void> data;
  external Pointer<_GList> next;
  external Pointer<_GList> prev;
}

final class _Gtk3 {
  _Gtk3._({
    required this.gMainContextDefault,
    required this.gMainContextIsOwner,
    required this.gListFree,
    required this.gMalloc0,
    required this.gFree,
    required this.gTypeCheckInstanceIsA,
    required this.gtkWindowListToplevels,
    required this.gtkContainerGetType,
    required this.gtkContainerGetChildren,
    required this.gtkWindowPresentWithTime,
    required this.gtkWidgetGetDisplay,
    required this.flViewGetType,
    required this.flViewGetEngine,
    required this.flViewGetId,
    required this.gdkWaylandDisplayGetType,
    required this.gdkWaylandDisplaySetStartupNotificationId,
    required this.gtkWidgetGetWindow,
    required this.gdkX11DisplayGetType,
    required this.gdkX11GetServerTime,
  });

  static bool _attempted = false;
  static _Gtk3? _cached;

  final Pointer<Void> Function() gMainContextDefault;
  final int Function(Pointer<Void>) gMainContextIsOwner;
  final void Function(Pointer<_GList>) gListFree;
  final Pointer<Void> Function(int) gMalloc0;
  final void Function(Pointer<Void>) gFree;
  final int Function(Pointer<Void>, int) gTypeCheckInstanceIsA;
  final Pointer<_GList> Function() gtkWindowListToplevels;
  final int Function() gtkContainerGetType;
  final Pointer<_GList> Function(Pointer<Void>) gtkContainerGetChildren;
  final void Function(Pointer<Void>, int) gtkWindowPresentWithTime;
  final Pointer<Void> Function(Pointer<Void>) gtkWidgetGetDisplay;
  final int Function() flViewGetType;
  final Pointer<Void> Function(Pointer<Void>) flViewGetEngine;
  final int Function(Pointer<Void>) flViewGetId;
  final int Function()? gdkWaylandDisplayGetType;
  final void Function(Pointer<Void>, Pointer<Uint8>)?
  gdkWaylandDisplaySetStartupNotificationId;
  final Pointer<Void> Function(Pointer<Void>)? gtkWidgetGetWindow;
  final int Function()? gdkX11DisplayGetType;
  final int Function(Pointer<Void>)? gdkX11GetServerTime;

  static _Gtk3? load() {
    if (_attempted) return _cached;
    _attempted = true;
    final libs = <DynamicLibrary>[DynamicLibrary.process()];
    for (final name in [
      'libflutter_linux_gtk.so',
      'libgtk-3.so.0',
      'libgdk-3.so.0',
      'libgobject-2.0.so.0',
      'libglib-2.0.so.0',
    ]) {
      try {
        libs.add(DynamicLibrary.open(name));
      } on ArgumentError {
        // Library is not loaded in this host (such as flutter_tester).
      }
    }

    Pointer<Void>? lookup(String symbol) {
      for (final lib in libs) {
        if (lib.providesSymbol(symbol)) return lib.lookup<Void>(symbol);
      }
      return null;
    }

    final gMainContextDefaultSym = lookup('g_main_context_default');
    final gMainContextIsOwnerSym = lookup('g_main_context_is_owner');
    final gListFreeSym = lookup('g_list_free');
    final gMalloc0Sym = lookup('g_malloc0');
    final gFreeSym = lookup('g_free');
    final gTypeCheckSym = lookup('g_type_check_instance_is_a');
    final gtkWindowListToplevelsSym = lookup('gtk_window_list_toplevels');
    final gtkContainerGetTypeSym = lookup('gtk_container_get_type');
    final gtkContainerGetChildrenSym = lookup('gtk_container_get_children');
    final gtkWindowPresentWithTimeSym = lookup('gtk_window_present_with_time');
    final gtkWidgetGetDisplaySym = lookup('gtk_widget_get_display');
    final flViewGetTypeSym = lookup('fl_view_get_type');
    final flViewGetEngineSym = lookup('fl_view_get_engine');
    final flViewGetIdSym = lookup('fl_view_get_id');

    if (gMainContextDefaultSym == null ||
        gMainContextIsOwnerSym == null ||
        gListFreeSym == null ||
        gMalloc0Sym == null ||
        gFreeSym == null ||
        gTypeCheckSym == null ||
        gtkWindowListToplevelsSym == null ||
        gtkContainerGetTypeSym == null ||
        gtkContainerGetChildrenSym == null ||
        gtkWindowPresentWithTimeSym == null ||
        gtkWidgetGetDisplaySym == null ||
        flViewGetTypeSym == null ||
        flViewGetEngineSym == null ||
        flViewGetIdSym == null) {
      return null;
    }

    final waylandTypeSym = lookup('gdk_wayland_display_get_type');
    final waylandStartupSym = lookup(
      'gdk_wayland_display_set_startup_notification_id',
    );
    final getWindowSym = lookup('gtk_widget_get_window');
    final x11TypeSym = lookup('gdk_x11_display_get_type');
    final x11TimeSym = lookup('gdk_x11_get_server_time');

    _cached = _Gtk3._(
      gMainContextDefault: gMainContextDefaultSym
          .cast<NativeFunction<Pointer<Void> Function()>>()
          .asFunction(),
      gMainContextIsOwner: gMainContextIsOwnerSym
          .cast<NativeFunction<Int32 Function(Pointer<Void>)>>()
          .asFunction(),
      gListFree: gListFreeSym
          .cast<NativeFunction<Void Function(Pointer<_GList>)>>()
          .asFunction(),
      gMalloc0: gMalloc0Sym
          .cast<NativeFunction<Pointer<Void> Function(Size)>>()
          .asFunction(),
      gFree: gFreeSym
          .cast<NativeFunction<Void Function(Pointer<Void>)>>()
          .asFunction(),
      gTypeCheckInstanceIsA: gTypeCheckSym
          .cast<NativeFunction<Int32 Function(Pointer<Void>, Size)>>()
          .asFunction(),
      gtkWindowListToplevels: gtkWindowListToplevelsSym
          .cast<NativeFunction<Pointer<_GList> Function()>>()
          .asFunction(),
      gtkContainerGetType: gtkContainerGetTypeSym
          .cast<NativeFunction<Size Function()>>()
          .asFunction(),
      gtkContainerGetChildren: gtkContainerGetChildrenSym
          .cast<NativeFunction<Pointer<_GList> Function(Pointer<Void>)>>()
          .asFunction(),
      gtkWindowPresentWithTime: gtkWindowPresentWithTimeSym
          .cast<NativeFunction<Void Function(Pointer<Void>, Uint32)>>()
          .asFunction(),
      gtkWidgetGetDisplay: gtkWidgetGetDisplaySym
          .cast<NativeFunction<Pointer<Void> Function(Pointer<Void>)>>()
          .asFunction(),
      flViewGetType: flViewGetTypeSym
          .cast<NativeFunction<Size Function()>>()
          .asFunction(),
      flViewGetEngine: flViewGetEngineSym
          .cast<NativeFunction<Pointer<Void> Function(Pointer<Void>)>>()
          .asFunction(),
      flViewGetId: flViewGetIdSym
          .cast<NativeFunction<Int64 Function(Pointer<Void>)>>()
          .asFunction(),
      gdkWaylandDisplayGetType: waylandTypeSym
          ?.cast<NativeFunction<Size Function()>>()
          .asFunction(),
      gdkWaylandDisplaySetStartupNotificationId: waylandStartupSym
          ?.cast<NativeFunction<Void Function(Pointer<Void>, Pointer<Uint8>)>>()
          .asFunction(),
      gtkWidgetGetWindow: getWindowSym
          ?.cast<NativeFunction<Pointer<Void> Function(Pointer<Void>)>>()
          .asFunction(),
      gdkX11DisplayGetType: x11TypeSym
          ?.cast<NativeFunction<Size Function()>>()
          .asFunction(),
      gdkX11GetServerTime: x11TimeSym
          ?.cast<NativeFunction<Uint32 Function(Pointer<Void>)>>()
          .asFunction(),
    );
    return _cached;
  }

  /// Whether this thread runs GLib's default main context, GTK's own.
  bool get onMainThread => gMainContextIsOwner(gMainContextDefault()) != 0;

  Pointer<Void>? windowForView(int engine, int viewId) {
    final flViewType = flViewGetType();
    final containerType = gtkContainerGetType();
    final toplevels = gtkWindowListToplevels();
    Pointer<Void>? found;
    try {
      for (var node = toplevels; node != nullptr; node = node.ref.next) {
        final window = node.ref.data;
        if (_containsView(window, flViewType, containerType, engine, viewId)) {
          found = window;
          break;
        }
      }
    } finally {
      gListFree(toplevels);
    }
    return found;
  }

  bool _containsView(
    Pointer<Void> widget,
    int flViewType,
    int containerType,
    int engine,
    int viewId,
  ) {
    if (widget == nullptr) return false;
    if (gTypeCheckInstanceIsA(widget, flViewType) != 0) {
      return flViewGetEngine(widget).address == engine &&
          flViewGetId(widget) == viewId;
    }
    if (gTypeCheckInstanceIsA(widget, containerType) == 0) return false;
    final children = gtkContainerGetChildren(widget);
    try {
      for (var node = children; node != nullptr; node = node.ref.next) {
        if (_containsView(
          node.ref.data,
          flViewType,
          containerType,
          engine,
          viewId,
        )) {
          return true;
        }
      }
    } finally {
      gListFree(children);
    }
    return false;
  }

  /// The time to present [window] with: the X server's own now, since a person has just clicked (a window manager keeps a window
  /// presented with no time behind the one in use), and 0, GDK's current time, elsewhere.
  int presentTime(Pointer<Void> window) {
    final getWindow = gtkWidgetGetWindow;
    final getX11Type = gdkX11DisplayGetType;
    final serverTime = gdkX11GetServerTime;
    if (getWindow == null || getX11Type == null || serverTime == null) return 0;
    final display = gtkWidgetGetDisplay(window);
    if (display == nullptr ||
        gTypeCheckInstanceIsA(display, getX11Type()) == 0) {
      return 0;
    }
    final surface = getWindow(window);
    return surface == nullptr ? 0 : serverTime(surface);
  }

  void setStartupNotificationId(Pointer<Void> window, String token) {
    final getWaylandType = gdkWaylandDisplayGetType;
    final setId = gdkWaylandDisplaySetStartupNotificationId;
    if (getWaylandType == null || setId == null) return;
    final display = gtkWidgetGetDisplay(window);
    if (display == nullptr) return;
    if (gTypeCheckInstanceIsA(display, getWaylandType()) == 0) return;
    final bytes = utf8.encode(token);
    final buffer = gMalloc0(bytes.length + 1).cast<Uint8>();
    try {
      buffer.asTypedList(bytes.length + 1)
        ..setAll(0, bytes)
        ..[bytes.length] = 0;
      setId(display, buffer);
    } finally {
      gFree(buffer.cast());
    }
  }

  void presentWithTime(Pointer<Void> window, int timestamp) =>
      gtkWindowPresentWithTime(window, timestamp);
}
