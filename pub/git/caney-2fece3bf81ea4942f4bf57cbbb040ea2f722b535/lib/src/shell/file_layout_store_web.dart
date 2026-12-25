import 'layout.dart' show SyncLayoutStore;

/// Keeps a text in a file. A page has none: `browserLayoutStore` keeps it there.
SyncLayoutStore fileLayoutStore(String path) =>
    throw UnsupportedError('fileLayoutStore: no files here');
