import 'dart:convert';
import 'dart:io';

import 'place.dart';
import 'unix_place.dart';
import 'win32_place.dart';

/// The place of [app] with [key], of this person in this session; null where apps are started once by the system itself.
AppPlace? placeOf(String app, String key) {
  // `flutter test` meets no app of whoever runs it.
  if (Platform.environment.containsKey('FLUTTER_TEST')) return null;
  if (Platform.isWindows) return Win32Place(placeName([app, key]));
  if (Platform.isLinux) {
    return UnixPlace(
      Platform.environment['XDG_RUNTIME_DIR'],
      placeName([app, key]),
    );
  }
  if (Platform.isMacOS) {
    return UnixPlace(Directory.systemTemp.path, placeName([app, key]));
  }
  return null;
}

/// A short name for [parts]: a path of a socket has room for about 100 bytes. It tells apart and hides nothing.
String placeName(List<String> parts) {
  final bytes = [
    for (final part in parts) ...[...utf8.encode(part), 0],
  ];
  // FNV-1a over 64 bits, from two starts.
  String hash(int from) {
    var hash = from;
    for (final byte in bytes) {
      hash = (hash ^ byte) * 0x100000001b3;
    }
    return [
      for (var shift = 48; shift >= 0; shift -= 16)
        (hash >>> shift & 0xFFFF).toRadixString(16).padLeft(4, '0'),
    ].join();
  }

  return hash(0xcbf29ce484222325) + hash(0x6c62272e07bb0142);
}

String currentFolder() {
  try {
    return Directory.current.path;
  } on FileSystemException {
    return '';
  }
}

/// What a launcher on Linux gave this start for its first window.
String? startToken() {
  if (!Platform.isLinux) return null;
  // GTK takes it out of the environment before Dart runs; the kernel has the one of the start.
  try {
    final all = utf8.decode(
      File('/proc/self/environ').readAsBytesSync(),
      allowMalformed: true,
    );
    return tokenIn(all.split('\x00'));
  } on FileSystemException {
    return null;
  }
}

/// The activation token among `NAME=value` lines.
String? tokenIn(List<String> environment) {
  for (final name in const ['XDG_ACTIVATION_TOKEN=', 'DESKTOP_STARTUP_ID=']) {
    for (final line in environment) {
      if (line.startsWith(name) && line.length > name.length) {
        return line.substring(name.length);
      }
    }
  }
  return null;
}
