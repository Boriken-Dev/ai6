import 'dart:js_interop';
import 'dart:typed_data';

import 'package:web/web.dart' as web;

import 'window_file.dart';

/// A file a browser handed over, read when asked. The `File` is kept as it is: a browser empties a drag's or a paste's data once its
/// handler returns, and the `File`s taken from it stay valid.
final class BrowserFile implements WindowFile {
  BrowserFile(this._file);

  final web.File _file;

  @override
  String get name => _file.name;

  @override
  String? get mimeType => _file.type.isEmpty ? null : _file.type;

  @override
  int? get size => _file.size;

  @override
  String? get path => null;

  @override
  Future<Uint8List> readAsBytes() async {
    final buffer = await _file.arrayBuffer().toDart;
    return buffer.toDart.asUint8List();
  }
}

/// The files of [list], in order; none for a null list.
List<WindowFile> browserFilesOf(web.FileList? list) => [
  if (list != null)
    for (var at = 0; at < list.length; at++) BrowserFile(list.item(at)!),
];
