import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';
import 'dart:typed_data';

import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

import '../web/view_document_web.dart';
import 'clipboard_system.dart';
import 'clipboard_types.dart';

// A browser gives its clipboard to the window that has the focus and the person's click, so each window of the app has one of its own;
// the page's tells of changes for all.

const _types = {
  ClipKind.text: 'text/plain',
  ClipKind.html: 'text/html',
  ClipKind.picture: 'image/png',
};

final _page = WholeClipboard(BrowserClipboard(web.window));

ClipboardWatch get clipboardWatch => _page.watch;

WholeClipboard clipboardOf(BuildContext context) {
  final view = View.maybeOf(context)?.viewId;
  final window = (view == null ? null : documentOfView(view))?.defaultView;
  return window == null || window.strictEquals(web.window).toDart
      ? _page
      : WholeClipboard(BrowserClipboard(window));
}

// What this app writes, in any of its windows: how many writes have their contents and are under way, and until when a change is taken for
// one that is done.
int _writing = 0;

// The copies of this app in all its windows, the last one's number.
int _copies = 0;

/// The app copies in another way: a write that still waits for its contents gives way to it.
void copiesElsewhere() => _copies++;

final _since = Stopwatch()..start();
Duration _ownUntil = Duration.zero;

/// The clipboard as a script of [window] has it: no files, no private marks, and contents that come later are fetched as they are written.
final class BrowserClipboard extends ClipboardSystem {
  BrowserClipboard(this.window);

  final web.Window window;
  JSFunction? _listener;

  // None outside a secure context.
  JSObject? get _clipboard {
    final navigator = window.navigator as JSObject;
    return navigator.has('clipboard')
        ? navigator['clipboard'] as JSObject?
        : null;
  }

  @override
  bool get tells => _clipboard?.has('onclipboardchange') ?? false;

  @override
  set onChange(void Function(ClipboardNews? news)? told) {
    final clipboard = _clipboard as web.EventTarget?;
    if (_listener case final before?) {
      clipboard?.removeEventListener('clipboardchange', before);
      _listener = null;
    }
    if (told == null) return;
    final listener = _listener = ((web.Event event) {
      if (_writing > 0 || _since.elapsed < _ownUntil) return told(null);
      final types = (event as JSObject)['types'];
      told(
        ClipboardNews(
          kinds: types == null
              ? null
              : _kindsOf([
                  for (final type in (types as JSArray<JSString>).toDart)
                    type.toDart,
                ]),
        ),
      );
    }).toJS;
    clipboard?.addEventListener('clipboardchange', listener);
  }

  static Set<ClipKind> _kindsOf(List<String> types) => {
    for (final MapEntry(:key, :value) in _types.entries)
      if (types.contains(value)) key,
  };

  @override
  ClipboardOffer? get held => null;

  @override
  Set<ClipKind> get neverTaken => const {ClipKind.files};

  @override
  LaterContents get later => LaterContents.written;

  @override
  Future<ClipboardAnswer> read(ClipboardQuery query) async {
    if (!(_clipboard?.has('read') ?? false)) return const ClipboardRefused();
    final tooLarge = <ClipKind>{};
    try {
      // Asked before anything is awaited, while the click still counts.
      final items = (await window.navigator.clipboard.read().toDart).toDart;
      Future<web.Blob?> blobOf(ClipKind kind) async {
        final type = _types[kind];
        if (type == null || !query.kinds.contains(kind)) return null;
        for (final item in items) {
          if (!item.types.toDart.any((it) => it.toDart == type)) continue;
          final blob = await item.getType(type).toDart;
          if (blob.size <= query.maxBytes) return blob;
          tooLarge.add(kind);
        }
        return null;
      }

      final text = await blobOf(ClipKind.text);
      final html = await blobOf(ClipKind.html);
      final picture = await blobOf(ClipKind.picture);
      return ClipboardRead(
        ClipboardContents(
          text: text == null
              ? null
              : someText((await text.text().toDart).toDart),
          html: html == null
              ? null
              : someText((await html.text().toDart).toDart),
          picture: picture == null
              ? null
              : (await picture.arrayBuffer().toDart).toDart.asUint8List(),
        ),
        tooLarge: tooLarge,
      );
    } on Object {
      // A refusal (`NotAllowedError`), or a clipboard that changed under the read.
      return const ClipboardRefused();
    }
  }

  @override
  Future<bool> write(ClipboardOffer offer) async {
    if (!(_clipboard?.has('write') ?? false)) return false;
    final number = ++_copies;
    final blobs = {
      for (final MapEntry(key: kind, value: type) in _types.entries)
        if (offer[kind] case final value?) type: _blobOf(value, type),
    };
    // One promise each, so that the click still counts while contents are fetched.
    final item = JSObject();
    var oneIsEmpty = false;
    for (final MapEntry(key: type, value: blob) in blobs.entries) {
      final promise = blob.then<web.Blob>((it) {
        if (number != _copies) throw StateError('something newer was copied');
        if (it != null) return it;
        oneIsEmpty = true;
        throw StateError('nothing to put on the clipboard');
      }).toJS;
      // A browser that refuses the write listens to it no more, and would tell the page of an error nobody caught.
      promise.toDart.ignore();
      item[type] = promise;
    }
    final all = Future.wait(blobs.values);
    var ours = false, done = false;
    // The browser writes no sooner: a change before that is another's.
    unawaited(
      all.then((_) {
        if (done || number != _copies) return;
        ours = true;
        _writing++;
      }),
    );
    var written = false;
    try {
      written = await _put(item);
      if (!written && oneIsEmpty) {
        // The kind that gave nothing refused the others with it: they are written without it.
        final got = Map.fromIterables(blobs.keys, await all);
        final rest = JSObject();
        got.forEach((type, blob) {
          if (blob != null) rest[type] = blob;
        });
        if (number == _copies && got.values.any((blob) => blob != null)) {
          written = await _put(rest);
        }
      }
      return written;
    } finally {
      done = true;
      if (ours) _writing--;
      // The browser tells of the change a moment after the write.
      if (written) {
        _ownUntil = _since.elapsed + const Duration(milliseconds: 500);
      }
    }
  }

  Future<bool> _put(JSObject item) async {
    try {
      await window.navigator.clipboard
          .write([web.ClipboardItem(item)].toJS)
          .toDart;
      return true;
    } on Object {
      return false;
    }
  }

  static Future<web.Blob?> _blobOf(ClipValue<Object> value, String type) async {
    final got = value.value ?? await value.fetch!();
    return got == null
        ? null
        : web.Blob(
            <JSAny>[got is Uint8List ? got.toJS : (got as String).toJS].toJS,
            web.BlobPropertyBag(type: type),
          );
  }
}
