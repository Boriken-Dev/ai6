import 'dart:io';

import 'package:flutter/foundation.dart' show listEquals;
import 'package:path_provider_windows/path_provider_windows.dart';

import '../app_name.dart';

/// The publisher earlier Windows builds named: Flutter's sample one.
const _formerPublisher = 'com.example';

/// What [carryOverSettings] did.
enum CarriedOver {
  /// Not Windows, or the former folder holds nothing.
  nothing,

  /// The new folder holds something, which is never written over.
  kept,

  /// The new folder now holds what the former one does.
  copied,

  /// The copy or its reading back failed, and the new folder holds nothing.
  failed,
}

/// Copies the settings folder of the former publisher to the present one. It must run before
/// anything reads a preference. The former folder is left as it is.
///
/// Everything is copied beside the new folder and read back first, so that the new folder never
/// holds a part of it.
Future<CarriedOver> carryOverSettings({
  Future<String?> Function()? support,
  bool? windows,
  Future<void> Function(File from, String to) copy = _copy,
}) async {
  if (!(windows ?? Platform.isWindows)) return CarriedOver.nothing;
  Directory? staging;
  try {
    // The folder `shared_preferences` reads, which asking for it creates.
    final path =
        await (support ?? PathProviderWindows().getApplicationSupportPath)();
    if (path == null) return CarriedOver.nothing;
    final next = Directory(path);
    if (_name(next.parent) != ooPublisher) return CarriedOver.nothing;
    final separator = Platform.pathSeparator;
    final former = Directory(
      '${next.parent.parent.path}$separator$_formerPublisher'
      '$separator${_name(next)}',
    );
    if (!await _holdsSomething(former)) return CarriedOver.nothing;
    if (await _holdsSomething(next)) return CarriedOver.kept;
    await next.parent.create(recursive: true);
    staging = await next.parent.createTemp('${_name(next)}.copy-');
    await for (final entry in former.list(recursive: true)) {
      final to = '${staging.path}${entry.path.substring(former.path.length)}';
      if (entry is Directory) {
        await Directory(to).create(recursive: true);
      } else if (entry is File) {
        await File(to).parent.create(recursive: true);
        await copy(entry, to);
        if (!listEquals(
          await entry.readAsBytes(),
          await File(to).readAsBytes(),
        )) {
          throw FileSystemException('the copy differs', to);
        }
      }
    }
    // Refused unless the folder is still empty.
    if (await next.exists()) await next.delete();
    await staging.rename(next.path);
    return CarriedOver.copied;
  } on Object {
    try {
      await staging?.delete(recursive: true);
    } on Object {
      // A leftover copy beside the folder is read by nothing.
    }
    return CarriedOver.failed;
  }
}

Future<void> _copy(File from, String to) => from.copy(to);

String _name(Directory folder) =>
    folder.uri.pathSegments.lastWhere((part) => part.isNotEmpty);

Future<bool> _holdsSomething(Directory folder) async =>
    await folder.exists() && !await folder.list().isEmpty;
