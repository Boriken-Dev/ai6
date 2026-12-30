import '../shell/layout.dart' show SyncLayoutStore;

/// Keeps a layout in the page's `localStorage` under [key]. Off the web there is none.
SyncLayoutStore browserLayoutStore(String key) =>
    throw UnsupportedError('browserLayoutStore: no browser storage here');
