import 'dart:io' show Platform;

import 'linux_tray.dart';
import 'macos_tray.dart';
import 'tray_system.dart';
import 'win32_tray.dart';

TraySystem? createTraySystem() {
  // `flutter test` puts nothing in the tray of whoever runs it.
  if (Platform.environment.containsKey('FLUTTER_TEST')) return null;
  if (Platform.isWindows) return Win32Tray();
  if (Platform.isLinux) return LinuxTray();
  if (Platform.isMacOS) return MacTray();
  return null;
}
