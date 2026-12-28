import 'dart:io' show Platform;

import 'anywhere_system.dart';
import 'macos_anywhere_keys.dart';
import 'portal_anywhere_keys.dart';
import 'win32_anywhere_keys.dart';
import 'x11_anywhere_keys.dart';

AnywhereSystem? createAnywhereSystem() {
  final environment = Platform.environment;
  // `flutter test` takes no keys from whoever runs it.
  if (environment.containsKey('FLUTTER_TEST')) return null;
  if (Platform.isWindows) return Win32AnywhereKeys();
  if (Platform.isMacOS) return MacAnywhereKeys();
  if (!Platform.isLinux) return null;
  // Under Wayland an X11 grab hears only what is typed into windows of X11.
  final wayland =
      (environment['WAYLAND_DISPLAY'] ?? '').isNotEmpty ||
      environment['XDG_SESSION_TYPE'] == 'wayland';
  if (wayland) return PortalAnywhereKeys();
  return (environment['DISPLAY'] ?? '').isEmpty ? null : X11AnywhereKeys();
}
