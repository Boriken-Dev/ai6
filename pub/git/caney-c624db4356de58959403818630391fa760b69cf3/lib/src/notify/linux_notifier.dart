import 'dart:async';

import 'package:flutter/foundation.dart';

import 'notify.dart';

/// A D-Bus call or connection failure on Linux.
final class BusFailure implements Exception {
  const BusFailure(this.message);

  final String message;

  @override
  String toString() => message;
}

/// The session bus notifications service (`org.freedesktop.Notifications`), as the notifier needs it: one implementation over
/// D-Bus and GTK 3, a stand-in in tests.
abstract interface class NotificationBus {
  /// Why the session bus cannot be used (no address or runtime bus socket), or null. Reads nothing on the bus.
  String? get unavailable;

  /// Registers signal handlers from the bus; opens nothing on the bus until [hasServer], [capabilities] or [notify] is called.
  void watch({
    required void Function(int id, String token) onActivationToken,
    required void Function(int id, String actionKey) onActionInvoked,
    required void Function(int id, int reason) onNotificationClosed,
    required void Function() onServerChanged,
  });

  /// Whether `org.freedesktop.Notifications` currently has an owner or can be activated.
  Future<bool> hasServer();

  /// Capabilities reported by `GetCapabilities`.
  Future<Set<String>> capabilities();

  /// Sends `Notify` and returns the server's notification id.
  Future<int> notify({
    required String appName,
    required int replacesId,
    required String title,
    required String body,
    required List<String> actions,
    required String? desktopEntry,
    required bool silent,
  });

  /// Sends `CloseNotification` for [id]; does not throw.
  Future<void> closeNotification(int id);

  /// Brings the app's main window to the front, using [activationToken] when given; does not throw.
  void bringToFront({String? activationToken});

  /// Closes the bus connection if one was opened.
  Future<void> close();
}

/// Escapes `&`, `<` and `>` for a server that advertises `body-markup`.
String escapeNotificationBody(String body) {
  final out = StringBuffer();
  for (var at = 0; at < body.length; at++) {
    final unit = body.codeUnitAt(at);
    out.write(switch (unit) {
      0x26 => '&amp;',
      0x3C => '&lt;',
      0x3E => '&gt;',
      _ => body[at],
    });
  }
  return out.toString();
}

/// [text] without the null character: a D-Bus string cannot hold it, and the bus closes a connection that sends one.
String _text(String text) => text.replaceAll('\u0000', '\uFFFD');

/// An [AppNotifier] over `org.freedesktop.Notifications` on the D-Bus session bus.
final class LinuxNotifier implements AppNotifier {
  LinuxNotifier(this._bus, {required this.appName, this.appId}) {
    _bus.watch(
      onActivationToken: _activationToken,
      onActionInvoked: _actionInvoked,
      onNotificationClosed: _notificationClosed,
      onServerChanged: _serverChanged,
    );
  }

  final NotificationBus _bus;
  final String appName;
  final String? appId;

  late final _leave = _Leave(this);
  final _byAppId = <String, _Entry>{};
  final _byServerId = <int, _Entry>{};
  final _asked = <String, int>{};
  final _pendingCloses = <Future<void>>[];
  int _shows = 0;
  final _opened = StreamController<String>.broadcast();
  Set<String>? _capabilities;
  NotifyLeave? _knownLeave;
  String? _problem;
  bool _disposed = false;
  // Shows run one after another, so the latest for an id is the one left on the server.
  Future<void> _queue = Future.value();

  @override
  ValueListenable<NotifyLeave> get leave => _leave;

  @override
  Stream<String> get opened => _opened.stream;

  @override
  String? get lastProblem => _problem;

  NotifyLeave _currentLeave() {
    if (_bus.unavailable != null) return NotifyLeave.unavailable;
    return _knownLeave ?? NotifyLeave.given;
  }

  void _setLeave(NotifyLeave now) {
    _knownLeave = now;
    _leave.tell(now);
  }

  @override
  Future<NotifyLeave> ask() async {
    final reason = _bus.unavailable;
    if (reason != null) {
      _problem = reason;
      _setLeave(NotifyLeave.unavailable);
      return NotifyLeave.unavailable;
    }
    try {
      final hasServer = await _bus.hasServer();
      if (hasServer) {
        _problem = null;
        _setLeave(NotifyLeave.given);
        return NotifyLeave.given;
      }
      _problem = 'No notification server is available on the session bus.';
      _setLeave(NotifyLeave.unavailable);
      return NotifyLeave.unavailable;
    } on BusFailure catch (failure) {
      _problem = failure.message;
      _setLeave(NotifyLeave.unavailable);
      return NotifyLeave.unavailable;
    }
  }

  @override
  Future<bool> show(AppNotice notice) {
    if (_disposed) return Future.value(false);
    final asked = ++_shows;
    _asked[notice.id] = asked;
    final done = _queue.then((_) => _show(notice, asked));
    _queue = done;
    return done;
  }

  Future<bool> _show(AppNotice notice, int asked) async {
    final id = notice.id;
    if (_disposed || _asked[id] != asked) return false;
    final reason = _bus.unavailable;
    if (reason != null) {
      _problem = reason;
      _setLeave(NotifyLeave.unavailable);
      return false;
    }

    final Set<String> caps;
    try {
      caps = _capabilities ??= await _bus.capabilities();
    } on BusFailure catch (failure) {
      _problem = failure.message;
      _setLeave(NotifyLeave.unavailable);
      return false;
    }

    if (_disposed || _asked[id] != asked) return false;

    final body = switch ((caps.contains('body'), notice.body)) {
      (true, final text?) => _text(
        caps.contains('body-markup') ? escapeNotificationBody(text) : text,
      ),
      _ => '',
    };
    final actions = caps.contains('actions')
        ? const ['default', '']
        : const <String>[];
    final desktopEntry = (appId != null && appId!.isNotEmpty) ? appId : null;
    final replacesId = _byAppId[id]?.serverId ?? 0;

    final int serverId;
    try {
      serverId = await _bus.notify(
        appName: appName,
        replacesId: replacesId,
        title: _text(notice.title),
        body: body,
        actions: actions,
        desktopEntry: desktopEntry,
        silent: notice.silent,
      );
    } on BusFailure catch (failure) {
      // The server answered before: this one notice was not shown, such as one of too many.
      _problem = failure.message;
      return false;
    }

    if (_disposed || !_asked.containsKey(id)) {
      await _bus.closeNotification(serverId);
      return false;
    }

    final previous = _byAppId[id];
    if (previous != null && previous.serverId != serverId) {
      _byServerId.remove(previous.serverId);
    }
    final entry = _Entry(id: id, serverId: serverId);
    _byAppId[id] = entry;
    _byServerId[serverId] = entry;

    if (_asked[id] != asked) return false;
    _problem = null;
    _setLeave(NotifyLeave.given);
    return true;
  }

  void _activationToken(int serverId, String token) {
    if (_disposed) return;
    final entry = _byServerId[serverId];
    if (entry == null) return;
    entry.activationToken = token;
  }

  void _actionInvoked(int serverId, String actionKey) {
    if (_disposed) return;
    final entry = _byServerId.remove(serverId);
    if (entry == null) return;
    if (identical(_byAppId[entry.id], entry)) {
      _byAppId.remove(entry.id);
    }
    try {
      _bus.bringToFront(activationToken: entry.activationToken);
    } on Object {
      // Giving the id still runs when the window cannot be brought forward.
    }
    _opened.add(entry.id);
    // Close after listeners receive the id in the next microtask.
    final close = Future.microtask(() => _bus.closeNotification(serverId));
    _pendingCloses.add(close);
    unawaited(close.whenComplete(() => _pendingCloses.remove(close)));
  }

  void _notificationClosed(int serverId, int reason) {
    final entry = _byServerId.remove(serverId);
    if (entry == null) return;
    if (identical(_byAppId[entry.id], entry)) {
      _byAppId.remove(entry.id);
    }
  }

  void _serverChanged() {
    _byAppId.clear();
    _byServerId.clear();
    _capabilities = null;
  }

  @override
  void withdraw(String id) {
    _asked.remove(id);
    final entry = _byAppId.remove(id);
    if (entry == null) return;
    _byServerId.remove(entry.serverId);
    unawaited(_bus.closeNotification(entry.serverId));
  }

  @override
  void dispose() {
    if (_disposed) return;
    _disposed = true;
    _asked.clear();
    for (final entry in _byAppId.values.toList()) {
      _byAppId.remove(entry.id);
      _byServerId.remove(entry.serverId);
      unawaited(_bus.closeNotification(entry.serverId));
    }
    _opened.close();
    unawaited(_closeAfterQueue());
  }

  Future<void> _closeAfterQueue() async {
    try {
      await _queue;
    } on Object {
      // Failures on in-flight shows were handled by _show.
    }
    if (_pendingCloses.isNotEmpty) {
      await Future.wait(_pendingCloses.toList());
    }
    await _bus.close();
  }
}

final class _Entry {
  _Entry({required this.id, required this.serverId});

  final String id;
  final int serverId;
  String? activationToken;
}

final class _Leave extends ChangeNotifier
    implements ValueListenable<NotifyLeave> {
  _Leave(this._notifier);

  final LinuxNotifier _notifier;
  NotifyLeave? _last;

  @override
  NotifyLeave get value => _notifier._currentLeave();

  @override
  void addListener(VoidCallback listener) {
    _last ??= value;
    super.addListener(listener);
  }

  void tell(NotifyLeave now) {
    final before = _last;
    _last = now;
    if (before != null && before != now) notifyListeners();
  }
}
