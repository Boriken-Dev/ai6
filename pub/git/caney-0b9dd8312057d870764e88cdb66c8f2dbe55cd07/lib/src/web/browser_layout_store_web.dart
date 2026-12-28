import 'package:web/web.dart' as web;

import '../shell/layout.dart' show SyncLayoutStore;

/// Keeps a layout in the page's `localStorage` under [key]. Where the browser refuses it (a setting of the
/// person's, a full store) the layout is kept while the page is open, and nothing is thrown. Each tab writes
/// the whole text, so the last one to change it is the one remembered.
SyncLayoutStore browserLayoutStore(String key) => _BrowserLayoutStore(key);

final class _BrowserLayoutStore implements SyncLayoutStore {
  _BrowserLayoutStore(this._key);

  final String _key;

  // What the browser did not take.
  String? _held;

  @override
  String? readNow() {
    if (_held case final held?) return held;
    try {
      return web.window.localStorage.getItem(_key);
    } on Object {
      return null;
    }
  }

  @override
  Future<String?> read() async => readNow();

  @override
  Future<void> write(String text) async {
    try {
      // The getter throws too, where storage is refused.
      web.window.localStorage.setItem(_key, text);
      _held = null;
    } on Object {
      _held = text;
    }
  }
}
