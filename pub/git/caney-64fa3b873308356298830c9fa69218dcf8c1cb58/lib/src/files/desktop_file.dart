import 'dart:io';
import 'dart:typed_data';

import 'package:file_selector/file_selector.dart' show XFile;

import 'window_file.dart';

/// A file the person chose on a desktop: it has a path, and its size is read from the file system when the object is made.
final class DesktopFile implements WindowFile {
  DesktopFile(this._file) : size = _sizeOf(_file.path);

  final XFile _file;

  static int? _sizeOf(String path) {
    try {
      return File(path).lengthSync();
    } on FileSystemException {
      return null;
    }
  }

  @override
  String get name => fileNameOf(_file.path);

  @override
  String? get mimeType => _file.mimeType;

  @override
  final int? size;

  @override
  String? get path => _file.path;

  @override
  Future<Uint8List> readAsBytes() => _file.readAsBytes();
}

/// The last part of [path], a folder's too when the path ends in a separator; a root gives its drive (`C:`) or `/`.
/// A backslash separates only on Windows: elsewhere it is part of a name.
String fileNameOf(String path, {bool? windows}) {
  final separator = (windows ?? Platform.isWindows)
      ? RegExp(r'[/\\]')
      : RegExp('/');
  final parts = path.split(separator).where((part) => part.isNotEmpty);
  return parts.isEmpty ? path : parts.last;
}
