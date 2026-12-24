import 'dart:io';

import 'linux_bus.dart';
import 'linux_notifier.dart';
import 'macos_notices.dart';
import 'macos_notifier.dart';
import 'notify.dart';
import 'platform_stub.dart' as stub;
import 'win32_toasts.dart';
import 'windows_notifier.dart';

/// Windows' toasts on Windows, the notification centre on macOS and `org.freedesktop.Notifications` on Linux; every other
/// platform has no way yet.
AppNotifier createAppNotifier({
  required String appName,
  String? appId,
  String? appIcon,
}) {
  if (Platform.isWindows) {
    return WindowsNotifier(
      Win32Toasts.instance,
      appName: appName,
      appId: appId,
      appIcon: appIcon,
    );
  }
  if (Platform.isLinux) {
    return LinuxNotifier(LinuxBus(), appName: appName, appId: appId);
  }
  if (Platform.isMacOS) return MacNotifier(MacPluginNotices());
  return stub.createAppNotifier(appName: appName, appId: appId);
}

/// Takes away what showing notices left: on Windows its toasts and the app id's keys, on macOS the notices of caney's that the
/// centre holds; nothing elsewhere.
void forgetNotices({required String appName, String? appId}) {
  if (Platform.isWindows) {
    WindowsNotifier.forgetWith(
      Win32Toasts.instance,
      appName: appName,
      appId: appId,
    );
  } else if (Platform.isMacOS) {
    MacNotifier.forgetWith(MacPluginNotices());
  }
}
