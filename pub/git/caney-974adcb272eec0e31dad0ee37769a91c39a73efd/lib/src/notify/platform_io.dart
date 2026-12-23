import 'dart:io';

import 'notify.dart';
import 'platform_stub.dart' as stub;
import 'win32_toasts.dart';
import 'windows_notifier.dart';

/// Windows' toasts on Windows; every other platform has no way yet.
AppNotifier createAppNotifier({required String appName, String? appId}) =>
    Platform.isWindows
    ? WindowsNotifier(Win32Toasts.instance, appName: appName, appId: appId)
    : stub.createAppNotifier(appName: appName, appId: appId);

/// Takes away what showing notices left on Windows; nothing elsewhere.
void forgetNotices({required String appName, String? appId}) {
  if (Platform.isWindows) {
    WindowsNotifier.forgetWith(
      Win32Toasts.instance,
      appName: appName,
      appId: appId,
    );
  }
}
