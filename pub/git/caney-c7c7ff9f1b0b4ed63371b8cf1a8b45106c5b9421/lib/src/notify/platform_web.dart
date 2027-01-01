import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'package:flutter/foundation.dart';
import 'package:web/web.dart' as web;

import 'browser_notifier.dart';
import 'notify.dart';

/// The browser's `Notification`, the opener's whichever window asks.
AppNotifier createAppNotifier({
  required String appName,
  String? appId,
  String? appIcon,
}) => BrowserNotifier(_Page(), appName: appName, appId: appId);

/// A page leaves nothing on the machine.
void forgetNotices({required String appName, String? appId}) {}

final class _Page implements NotifyBrowser {
  @override
  String? get unavailable {
    if (!globalContext.has('Notification')) {
      return 'This browser has no Notification.';
    }
    if (!web.window.top.strictEquals(web.window).toDart) {
      return 'A page in a frame cannot show notices.';
    }
    if (!web.window.isSecureContext) {
      return 'A page shows notices only on https or localhost.';
    }
    return null;
  }

  @override
  String get permission => web.Notification.permission;

  @override
  Future<String> requestPermission() async =>
      (await web.Notification.requestPermission().toDart).toDart;

  @override
  NotifyShown create({
    required String title,
    String? body,
    required String tag,
    required bool silent,
    required VoidCallback onClick,
    required VoidCallback onClose,
  }) {
    final notification = web.Notification(
      title,
      web.NotificationOptions(
        body: body ?? '',
        tag: tag,
        silent: silent ? true : null,
      ),
    );
    notification.onclick = ((web.Event _) => onClick()).toJS;
    notification.onclose = ((web.Event _) => onClose()).toJS;
    return _Shown(notification);
  }

  @override
  void bringToFront() => web.window.focus();

  @override
  VoidCallback? watchPermission(VoidCallback changed) {
    final navigator = web.window.navigator as JSObject;
    if (!navigator.has('permissions')) return null;
    var stopped = false;
    web.PermissionStatus? status;
    final listener = ((web.Event _) => changed()).toJS;
    try {
      final descriptor = JSObject()..['name'] = 'notifications'.toJS;
      web.window.navigator.permissions
          .query(descriptor)
          .toDart
          .then((found) {
            if (stopped) return;
            status = found;
            found.addEventListener('change', listener);
          })
          // A browser that does not know the name says nothing; `permission` still answers when read.
          .catchError((Object _) {});
    } on Object {
      return null;
    }
    return () {
      stopped = true;
      status?.removeEventListener('change', listener);
      status = null;
    };
  }
}

final class _Shown implements NotifyShown {
  _Shown(this._notification);

  final web.Notification _notification;

  @override
  void close() => _notification.close();
}
