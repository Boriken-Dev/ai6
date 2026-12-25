import 'dart:js_interop';

import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

import 'view_document_web.dart' show documentOfView;

void Function()? _release;

/// The browser's own menu stays away for the press or key that goes on now, which opens a menu of the app's.
///
/// Its event comes with the press on some systems and with the release on others, so it is held until it came or another press began.
void holdBrowserMenu(BuildContext context) {
  _release?.call();
  final document = documentOfView(View.of(context).viewId);
  if (document == null) return;
  final capture = web.AddEventListenerOptions(capture: true);
  late final JSFunction menu, down;
  void release() {
    document.removeEventListener('contextmenu', menu, capture);
    document.removeEventListener('pointerdown', down, capture);
    _release = null;
  }

  menu = ((web.Event event) {
    event.preventDefault();
    release();
  }).toJS;
  down = ((web.Event _) => release()).toJS;
  document.addEventListener('contextmenu', menu, capture);
  document.addEventListener('pointerdown', down, capture);
  _release = release;
}
