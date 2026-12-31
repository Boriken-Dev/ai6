import 'dart:io' show Platform;

import '../files/linux_gtk.dart' show LinuxGtkCalls;
import 'macos_places.dart';
import 'place_system.dart';
import 'win32_places.dart';
import 'x11_places.dart';

/// Null where a window's place is not told: Wayland, and a phone.
PlaceSystem? createPlaceSystem() {
  // An app's tests do not depend on the displays of the machine they run on.
  if (Platform.environment.containsKey('FLUTTER_TEST')) return null;
  if (Platform.isWindows) return Win32Places();
  if (Platform.isLinux && LinuxGtkCalls.inApp && onX11) return X11Places();
  if (Platform.isMacOS && MacPlaces.usable) return MacPlaces();
  return null;
}
