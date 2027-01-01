import 'dart:js_interop';
import 'dart:ui' show loadFontFromList;

import 'package:flutter/foundation.dart' show debugPrint;
import 'package:flutter_web_plugins/flutter_web_plugins.dart' show Registrar;

import '../page_face.dart';

// What `caneyStart({ monospace: true })` leaves (tool/web/caney_bootstrap.js): the face's files, those that loaded.
@JS('caneyMonospace')
external JSPromise<JSArray<JSUint8Array>>? get _face;

/// caney's plugin of the web, which Flutter registers before the app's `main`.
abstract final class CaneyWeb {
  static void registerWith(Registrar registrar) {
    final face = _face;
    if (face != null) _take(face);
  }

  // The engine's fonts are those of every view, the app's windows included, and it has the text laid out again as one
  // is added.
  static Future<void> _take(JSPromise<JSArray<JSUint8Array>> face) async {
    pageFaceComing = true;
    try {
      for (final file in (await face.toDart).toDart) {
        try {
          await loadFontFromList(file.toDart, fontFamily: 'monospace');
        } on Object catch (error) {
          // A file cut short, say: the page goes on without it, as where it did not load.
          debugPrint('caney: a file of the monospace face is no font ($error)');
        }
      }
    } finally {
      pageFaceComing = false;
    }
  }
}
