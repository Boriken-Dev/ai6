import 'dart:js_interop';
import 'dart:js_interop_unsafe';
import 'dart:ui_web' as ui_web;

import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

/// The element the view [viewId] is drawn into, or null when it names no view.
///
/// What a window's document gives is of that window's own classes, so these are plain casts, never `isA` (an `instanceof` of this
/// window's class, which a node of another window is not).
web.Element? hostOfView(int viewId) {
  try {
    final host = ui_web.views.getHostElement(viewId);
    return host.isA<JSObject>() ? host as web.Element : null;
  } on Object {
    // A view that is gone has no host.
    return null;
  }
}

/// The document of the window the view [viewId] is drawn in, or null when it names no view.
web.Document? documentOfView(int viewId) {
  final host = hostOfView(viewId);
  if (host == null) return null;
  final document = (host as JSObject)['ownerDocument'];
  return document.isA<JSObject>() ? document as web.Document : null;
}

/// The `ownerDocument` of the host element for [context]'s view (a `web.Document`), or null if none.
Object? viewDocument(BuildContext context) =>
    documentOfView(View.of(context).viewId);
