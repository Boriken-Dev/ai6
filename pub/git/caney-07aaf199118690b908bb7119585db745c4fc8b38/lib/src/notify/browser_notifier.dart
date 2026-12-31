import 'dart:async';

import 'package:flutter/foundation.dart';

import 'notify.dart';

/// What a browser's `Notification` gives the notifier. The web build implements it over the browser's own objects; this file knows no
/// platform, so the rules below are tested without a browser.
abstract interface class NotifyBrowser {
  /// Why this page has no way (a frame, a page that is not https or localhost, no `Notification`), or null.
  String? get unavailable;

  /// `Notification.permission`: `default`, `granted` or `denied`.
  String get permission;

  /// `Notification.requestPermission()`; the call is made when this one is, so it is in the click that made it.
  Future<String> requestPermission();

  /// `new Notification(...)`; throws where the browser refuses the constructor. [onClick] and [onClose] are its events.
  NotifyShown create({
    required String title,
    String? body,
    required String tag,
    required bool silent,
    required VoidCallback onClick,
    required VoidCallback onClose,
  });

  /// Brings the app's page, or its main window, to the front.
  void bringToFront();

  /// Calls [changed] when the person changes the permission in the browser; returns what stops it, or null where the browser does
  /// not say.
  VoidCallback? watchPermission(VoidCallback changed);
}

abstract interface class NotifyShown {
  void close();
}

/// An [AppNotifier] over a browser's `Notification`: the page's own, with no service worker.
final class BrowserNotifier implements AppNotifier {
  BrowserNotifier(this._browser, {required this.appName, this.appId});

  final NotifyBrowser _browser;
  final String appName;
  final String? appId;

  late final _Leave _leave = _Leave(_browser);
  final _shown = <String, _Entry>{};
  final _opened = StreamController<String>.broadcast();
  String? _problem;
  bool _disposed = false;

  @override
  ValueListenable<NotifyLeave> get leave => _leave;

  @override
  Stream<String> get opened => _opened.stream;

  @override
  String? get lastProblem => _problem;

  @override
  Future<NotifyLeave> ask() async {
    final reason = _browser.unavailable;
    if (reason != null) {
      _problem = reason;
      return NotifyLeave.unavailable;
    }
    // The question is put before anything is awaited: a browser takes it only inside the click that asked.
    if (_leave.value == NotifyLeave.notAsked && !_disposed) {
      try {
        await _browser.requestPermission();
        _problem = null;
      } on Object {
        _problem = 'The browser did not take the question.';
      }
      _leave.refresh();
    }
    return _leave.value;
  }

  @override
  Future<bool> show(AppNotice notice) async {
    if (_disposed) return false;
    final reason = _browser.unavailable;
    if (reason != null) {
      _problem = reason;
      return false;
    }
    if (_leave.value != NotifyLeave.given) {
      _problem = null;
      return false;
    }
    final entry = _Entry();
    try {
      entry.shown = _browser.create(
        title: notice.title,
        body: notice.body,
        tag: '${appId ?? appName}:${notice.id}',
        silent: notice.silent,
        onClick: () => _clicked(notice.id, entry),
        onClose: () => _closed(notice.id, entry),
      );
    } on Object {
      _problem = 'The browser would not show the notice (some browsers on a phone allow it only from a service worker).';
      return false;
    }
    _problem = null;
    _shown[notice.id] = entry;
    return true;
  }

  void _clicked(String id, _Entry entry) {
    if (_disposed || entry.clicked || !identical(_shown[id], entry)) return;
    entry.clicked = true;
    _browser.bringToFront();
    _shown.remove(id);
    entry.shown?.close();
    _opened.add(id);
  }

  void _closed(String id, _Entry entry) {
    // The browser tells a notice closed when another replaces it: that one is not the one shown now.
    if (identical(_shown[id], entry)) _shown.remove(id);
  }

  @override
  void withdraw(String id) {
    _shown.remove(id)?.shown?.close();
  }

  @override
  void dispose() {
    if (_disposed) return;
    _disposed = true;
    for (final entry in _shown.values.toList()) {
      entry.shown?.close();
    }
    _shown.clear();
    _leave.stop();
    _opened.close();
  }
}

final class _Entry {
  NotifyShown? shown;
  bool clicked = false;
}

/// [BrowserNotifier.leave]: the browser's permission as it is when read, told to listeners when it changes.
final class _Leave extends ChangeNotifier
    implements ValueListenable<NotifyLeave> {
  _Leave(this._browser);

  final NotifyBrowser _browser;
  VoidCallback? _stop;
  bool _watching = false;
  NotifyLeave? _last;

  @override
  NotifyLeave get value => _browser.unavailable != null
      ? NotifyLeave.unavailable
      : switch (_browser.permission) {
          'granted' => NotifyLeave.given,
          'denied' => NotifyLeave.refused,
          _ => NotifyLeave.notAsked,
        };

  /// Tells the listeners when [value] is not what they were told last.
  void refresh() {
    final now = value;
    if (now == _last) return;
    _last = now;
    notifyListeners();
  }

  @override
  void addListener(VoidCallback listener) {
    super.addListener(listener);
    if (_watching) return;
    _watching = true;
    _last = value;
    _stop = _browser.watchPermission(refresh);
  }

  @override
  void removeListener(VoidCallback listener) {
    super.removeListener(listener);
    if (!hasListeners) stop();
  }

  void stop() {
    _watching = false;
    _stop?.call();
    _stop = null;
  }
}
