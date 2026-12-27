import 'dart:io' show Platform;

import 'flutter_touches.dart';
import 'linux_person.dart';
import 'linux_person_calls.dart';
import 'macos_person.dart';
import 'person_here.dart';
import 'system_person.dart';
import 'win32_person.dart';

PersonHere createPersonHere() => SystemPersonHere(_choose());

PersonSystem _choose() {
  // `flutter test` sets it: a test hears nothing of the computer of whoever runs it.
  if (Platform.environment.containsKey('FLUTTER_TEST')) {
    return const SilentSystem();
  }
  if (Platform.isWindows) return Win32Person();
  if (Platform.isMacOS) return MacPerson();
  if (Platform.isLinux) {
    return LinuxPerson(
      open: openPersonBus,
      x11: X11Idle(),
      touches: appTouches,
    );
  }
  return const SilentSystem();
}
