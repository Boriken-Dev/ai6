import 'dart:js_interop';

import 'package:flutter/services.dart' show TextEditingValue, TextSelection;
import 'package:web/web.dart' as web;

import '../web/view_document_web.dart';

/// Gives [copies] each copy and cut the browser is about to make, by its keys or its menu, from the field being typed in in the view [viewId],
/// inside the browser's event. True: the browser makes none. [isSeen] says whether the app's field that holds a text shows it. What is returned stops it.
void Function() hearFieldCopies(
  int viewId, {
  required bool Function(String text) isSeen,
  required bool Function(TextEditingValue shown, {required bool cut}) copies,
}) {
  final document = documentOfView(viewId);
  if (document == null) return () {};
  final heard = ((web.Event event) {
    // Another field took it.
    if (event.defaultPrevented) return;
    final shown = _shownIn(event.target as web.Element?);
    if (shown != null && copies(shown, cut: event.type == 'cut')) {
      event.preventDefault();
    }
  }).toJS;
  // The engine leaves a field that is revealed as it is typed in a password's element, of which a browser copies nothing, nor says so. It is
  // put right before the key or the browser's menu acts.
  final readied = ((web.Event _) {
    // Not `document.activeElement`, which in the page may be that of the window used last.
    final input = document.querySelector(
      'input[type=password]:focus',
    ) as web.HTMLInputElement?;
    if (input == null || !_isEngines(input) || !isSeen(input.value)) return;
    final (_, start, end) = _of(input);
    // Read before the type turns: a selection made backwards stays so, and Shift+Arrow moves the end it did.
    final direction = input.selectionDirection ?? 'none';
    input
      ..type = 'text'
      ..setSelectionRange(start, end, direction);
  }).toJS;
  final capture = web.EventListenerOptions(capture: true);
  final all = {
    'copy': heard,
    'cut': heard,
    'keydown': readied,
    'contextmenu': readied,
  };
  all.forEach((type, listener) {
    document.addEventListener(type, listener, capture);
  });
  return () => all.forEach((type, listener) {
    document.removeEventListener(type, listener, capture);
  });
}

/// Keeps the browser's focus in the field being typed in, in the view [viewId], through a press or a click on whatever else [covers] says is
/// on the field: a button in it. With semantics on, the engine lets go of a field's element that loses the focus while Flutter may still type
/// there, and throws as that field is then revealed or hidden. What is returned stops it.
void Function() keepFieldFocus(
  int viewId, {
  required bool Function(double x, double y) covers,
}) {
  final document = documentOfView(viewId);
  final window = document?.defaultView;
  if (document == null || window == null) return () {};
  // Whether [target], met at this point, is on the field being typed in and is not the field's own element, which takes the focus.
  bool isOnField(web.Element? target, num x, num y) {
    if (target == null ||
        const ['input', 'textarea'].contains(target.localName)) {
      return false;
    }
    // Only the engine's elements for semantics have the mark.
    if (document.querySelector('[data-semantics-role="text-field"]:focus') ==
        null) {
      return false;
    }
    final view = target.closest('flutter-view')?.getBoundingClientRect();
    return view != null && covers(x - view.x, y - view.y);
  }

  // Against the browser's own focus, which goes to what is pressed.
  final pressed = ((web.MouseEvent event) {
    final target = event.target as web.Element?;
    if (isOnField(target, event.clientX, event.clientY)) event.preventDefault();
  }).toJS;
  // Against the engine's: a click on a button at whole coordinates, or in the page's corner, it takes for a screen reader's, and gives that
  // button the focus. It hears this one after the window does, with coordinates that are neither.
  final clicked = ((web.MouseEvent event) {
    final target = event.target as web.Element?;
    // A screen reader's click may be nowhere: where its element is counts.
    final box = target?.getBoundingClientRect();
    if (box == null ||
        !isOnField(target, box.x + box.width / 2, box.y + box.height / 2)) {
      return;
    }
    final elsewhere =
        {'value': -1.5, 'configurable': true}.jsify()! as JSObject;
    _defineProperty(event, 'clientX', elsewhere);
    _defineProperty(event, 'clientY', elsewhere);
  }).toJS;
  final capture = web.EventListenerOptions(capture: true);
  document.addEventListener('mousedown', pressed, capture);
  window.addEventListener('click', clicked, capture);
  return () {
    document.removeEventListener('mousedown', pressed, capture);
    window.removeEventListener('click', clicked, capture);
  };
}

@JS('Object.defineProperty')
external void _defineProperty(
  JSObject object,
  String name,
  JSObject descriptor,
);

// Not one that a script makes to copy a text from.
bool _isEngines(web.Element? element) =>
    element?.closest('flt-text-editing-host, flt-semantics-host') != null;

// What the engine's field [element] holds; null for any other.
TextEditingValue? _shownIn(web.Element? element) {
  if (!_isEngines(element)) return null;
  // By its name: an element of a window's document is of that window's classes.
  final (text, start, end) = switch (element!.localName) {
    'input' => _of(element as web.HTMLInputElement),
    'textarea' => _ofArea(element as web.HTMLTextAreaElement),
    _ => (null, 0, 0),
  };
  return text == null
      ? null
      : TextEditingValue(
          text: text,
          selection: TextSelection(baseOffset: start, extentOffset: end),
        );
}

(String?, int, int) _of(web.HTMLInputElement field) =>
    (field.value, field.selectionStart ?? 0, field.selectionEnd ?? 0);

(String?, int, int) _ofArea(web.HTMLTextAreaElement field) =>
    (field.value, field.selectionStart, field.selectionEnd);
