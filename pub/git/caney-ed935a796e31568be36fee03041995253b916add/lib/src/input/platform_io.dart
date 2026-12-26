import 'dart:io' show Platform;

import '../files/linux_gtk.dart' show LinuxGtkCalls;
import 'linux_input.dart';
import 'pointer_lock.dart';
import 'pointer_picture.dart';
import 'recentred_pointer.dart';
import 'system_keys.dart';
import 'unavailable.dart';
import 'win32_calls.dart';
import 'win32_keys.dart';

// `flutter test` sets it: a test takes nothing from the machine of whoever runs it.
final _inTest = Platform.environment.containsKey('FLUTTER_TEST');

KeyHold createKeyHold() {
  if (_inTest) return NoKeys();
  if (Platform.isWindows) return Win32Keys(Win32KeyboardCalls());
  if (Platform.isLinux && LinuxGtkCalls.inApp) return createLinuxKeys();
  return NoKeys();
}

PointerHold createPointerHold() {
  if (_inTest) return NoPointer();
  if (Platform.isWindows) return RecentredPointer(Win32PointerCalls());
  if (Platform.isLinux && LinuxGtkCalls.inApp) return createLinuxPointer();
  return NoPointer();
}

PictureCursors? createPictureCursors() {
  if (_inTest) return null;
  if (Platform.isWindows) return PictureCursors(Win32PictureCalls());
  if (Platform.isLinux && LinuxGtkCalls.inApp) {
    return PictureCursors(GdkPictureCalls());
  }
  return null;
}
