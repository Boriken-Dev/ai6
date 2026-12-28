import 'dart:io';

import 'linux_login_start.dart';
import 'login_start.dart';
import 'macos_login_start.dart';
import 'win32_login_start.dart';

LoginStartSystem? createLoginStart({
  required String app,
  required String name,
  required String word,
}) {
  // `flutter test` changes nothing for whoever runs it.
  if (Platform.environment.containsKey('FLUTTER_TEST')) return null;
  if (Platform.isMacOS) return const MacLoginStart();
  final program = Platform.resolvedExecutable;
  if (Platform.isWindows) {
    return isPackaged()
        ? null
        : Win32LoginStart(app: app, program: program, word: word);
  }
  if (!Platform.isLinux) return null;
  final place = entryPlace(Platform.environment, program);
  return place == null
      ? null
      : LinuxLoginStart(
          folder: place.folder,
          app: app,
          name: name,
          program: place.program,
          word: word,
        );
}
