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

  // The last part of the path, whichever separator the dialog used.
  @override
  String get name => _file.path.split(RegExp(r'[/\\]')).last;

  @override
  String? get mimeType => _file.mimeType;

  @override
  final int? size;

  @override
  String? get path => _file.path;

  @override
  Future<Uint8List> readAsBytes() => _file.readAsBytes();
}
