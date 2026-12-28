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

void Function()? _withdraw;

/// Selects [text] in the view's document, at [at] under the pointer, so that the browser's menu has it to copy.
///
/// Held until the next press or key.
void offerCopyToBrowserMenu(BuildContext context, Offset at, String text) {
  _withdraw?.call();
  final document = documentOfView(View.of(context).viewId);
  final body = document?.body;
  final selection = document?.defaultView?.getSelection();
  if (document == null || body == null || selection == null) return;
  final holder = document.createElement('div') as web.HTMLElement
    ..textContent = text;
  holder.style
    ..position = 'fixed'
    ..left = '${at.dx - 2}px'
    ..top = '${at.dy - 2}px'
    ..width = '4px'
    ..height = '4px'
    ..overflow = 'hidden'
    ..opacity = '0'
    ..whiteSpace = 'pre'
    ..zIndex = '2147483647'
    ..setProperty('user-select', 'text');
  body.append(holder);
  final range = document.createRange()..selectNodeContents(holder);
  selection
    ..removeAllRanges()
    ..addRange(range);
  final capture = web.AddEventListenerOptions(capture: true);
  late final JSFunction withdraw;
  void remove() {
    document.removeEventListener('pointerdown', withdraw, capture);
    document.removeEventListener('keyup', withdraw, capture);
    selection.removeAllRanges();
    holder.remove();
    _withdraw = null;
  }

  withdraw = ((web.Event _) => remove()).toJS;
  // Added after the press that goes on has been told to the document.
  document.addEventListener('pointerdown', withdraw, capture);
  document.addEventListener('keyup', withdraw, capture);
  _withdraw = remove;
}
