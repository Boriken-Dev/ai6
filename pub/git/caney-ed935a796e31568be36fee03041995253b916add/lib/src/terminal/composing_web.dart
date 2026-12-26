import 'dart:js_interop';
import 'dart:ui' show VoidCallback;

import 'package:web/web.dart' as web;

import '../web/view_document_web.dart';

/// Keeps what an input method has not finished from Flutter's text input, in the window the view [viewId] is drawn in, while [focused].
///
/// With semantics on, Flutter's engine hears no composition in its field and gives each step of one as text that was typed
/// (`SemanticsTextEditingStrategy.addEventHandlers`), which a program would get. Without semantics it does, and nothing is kept.
VoidCallback holdCompositions(
  int? viewId, {
  required bool Function() focused,
  required void Function(bool composing) onComposing,
}) {
  final document =
      (viewId == null ? null : documentOfView(viewId)) ?? web.document;
  final window = document.defaultView ?? web.window;
  web.EventTarget? field;

  final start = ((web.Event event) {
    final target = event.target;
    if (target == null || !focused()) return;
    // Cast plainly: a window's element is of that window's own class.
    final element = target as web.Element;
    if (element.getAttribute('data-semantics-role') != 'text-field') return;
    field = target;
    onComposing(true);
  }).toJS;
  final held = ((web.Event event) {
    if (field != null) event.stopImmediatePropagation();
  }).toJS;
  final end = ((web.Event _) {
    final done = field;
    if (done == null) return;
    field = null;
    onComposing(false);
    // The engine reads the finished text; Firefox gives an event of its own after this one, and Chrome gave it before.
    done.dispatchEvent(web.Event('input', web.EventInit(bubbles: true)));
  }).toJS;

  // At the window and on the way down, before any listener of the engine's.
  window.addEventListener('compositionstart', start, true.toJS);
  window.addEventListener('input', held, true.toJS);
  window.addEventListener('selectionchange', held, true.toJS);
  window.addEventListener('compositionend', end, true.toJS);
  return () {
    window.removeEventListener('compositionstart', start, true.toJS);
    window.removeEventListener('input', held, true.toJS);
    window.removeEventListener('selectionchange', held, true.toJS);
    window.removeEventListener('compositionend', end, true.toJS);
    if (field != null) onComposing(false);
    field = null;
  };
}
