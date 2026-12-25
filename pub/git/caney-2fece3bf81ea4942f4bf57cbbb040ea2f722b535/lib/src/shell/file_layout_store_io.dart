import 'dart:io';

import 'layout.dart' show SyncLayoutStore;

/// Keeps a text in the file at [path], whose folder is made when it is first written. In a browser it throws an
/// `UnsupportedError`: `browserLayoutStore` is for a page.
SyncLayoutStore fileLayoutStore(String path) => _FileLayoutStore(File(path));

final class _FileLayoutStore implements SyncLayoutStore {
  _FileLayoutStore(this._file);

  final File _file;
  Future<void> _last = Future.value();

  @override
  String? readNow() => _file.existsSync() ? _file.readAsStringSync() : null;

  @override
  Future<String?> read() async => readNow();

  // One after another: two writes at once would be in one file.
  @override
  Future<void> write(String text) {
    final before = _last.then<void>((_) {}, onError: (_) {});
    return _last = before.then((_) => _put(text));
  }

  // Renamed into place, so that a program that ends meanwhile leaves the text before or this one, and never a part of it.
  Future<void> _put(String text) async {
    final part = File('${_file.path}.part');
    await part.create(recursive: true);
    await part.writeAsString(text, flush: true);
    await part.rename(_file.path);
  }
}
