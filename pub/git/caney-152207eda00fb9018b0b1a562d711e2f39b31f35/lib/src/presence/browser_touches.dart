import 'dart:js_interop';

import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

import '../web/view_document_web.dart';
import 'app_touches.dart';

/// The page's own keys and pointer, and those of every window it opened.
final AppTouches appTouches = BrowserTouches();

/// What the person does in the page and in every window of the app, heard in each window's own document, before anything there can keep it.
/// A frame inside them keeps its input to itself.
final class BrowserTouches extends AppTouches with WidgetsBindingObserver {
  static const _types = [
    'pointerdown',
    'pointermove',
    'wheel',
    'keydown',
    // A phone's keyboard tells keys of no name, or none.
    'input',
  ];

  /// Whether what a script made counts too: a test's.
  @visibleForTesting
  static bool scriptsCount = false;

  final _windows = <web.Window>[];
  (num, num)? _at;

  /// How many windows are heard.
  @visibleForTesting
  int get heard => _windows.length;

  late final JSFunction _hear = ((web.Event event) {
    if (!event.isTrusted && !scriptsCount) return;
    if (event.type == 'pointermove') {
      // A browser tells a motion too as the page moves under a pointer that rests. One that is locked rests, and moves by movement alone.
      final move = event as web.PointerEvent;
      final at = (move.screenX, move.screenY);
      if (at == _at && move.movementX == 0 && move.movementY == 0) return;
      _at = at;
    }
    touched();
  }).toJS;

  @override
  void begin() {
    WidgetsBinding.instance.addObserver(this);
    _follow();
  }

  @override
  void end() {
    WidgetsBinding.instance.removeObserver(this);
    _windows.toList().forEach(_leave);
  }

  // The engine says so as a view comes and goes.
  @override
  void didChangeMetrics() => _follow();

  static bool _same(web.Window a, web.Window b) => a.strictEquals(b).toDart;

  void _follow() {
    final now = [
      web.window,
      for (final view in WidgetsBinding.instance.platformDispatcher.views)
        ?documentOfView(view.viewId)?.defaultView,
    ];
    for (final window in _windows.toList()) {
      if (!now.any((each) => _same(each, window))) _leave(window);
    }
    for (final window in now) {
      if (_windows.any((each) => _same(each, window))) continue;
      _windows.add(window);
      for (final type in _types) {
        window.addEventListener(
          type,
          _hear,
          web.AddEventListenerOptions(capture: true, passive: true),
        );
      }
    }
  }

  void _leave(web.Window window) {
    _windows.remove(window);
    try {
      for (final type in _types) {
        window.removeEventListener(type, _hear, true.toJS);
      }
    } on Object {
      // A window that is closed may not be there to ask.
    }
  }
}
