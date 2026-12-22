import 'dart:js_interop';
import 'dart:js_interop_unsafe';
import 'dart:ui_web' as ui_web;

import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

/// The `ownerDocument` of the host element for [context]'s view (a `web.Document`), or null if none.
Object? viewDocument(BuildContext context) {
  final host = ui_web.views.getHostElement(View.of(context).viewId);
  if (!host.isA<JSObject>()) return null;
  final document = (host as JSObject)['ownerDocument'];
  return document.isA<JSObject>() ? document as web.Document : null;
}
