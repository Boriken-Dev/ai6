import 'dart:io' show Platform;

import 'linux_main_show.dart';
import 'macos_main_show.dart';
import 'main_show.dart';
import 'win32_main_show.dart';

MainShow createMainShow() {
  // A test's windows are not of a system.
  if (Platform.environment.containsKey('FLUTTER_TEST')) {
    return const NoMainShow();
  }
  if (Platform.isWindows) return Win32MainShow();
  if (Platform.isLinux) return LinuxMainShow();
  if (Platform.isMacOS) return MacMainShow();
  return const NoMainShow();
}
