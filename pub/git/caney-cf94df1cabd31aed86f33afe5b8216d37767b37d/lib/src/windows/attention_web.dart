import 'dart:async';
import 'dart:js_interop';

import 'package:flutter/foundation.dart';
import 'package:web/web.dart' as web;

import 'tab_attention_web.dart';

/// Whether any window of the app has the keyboard focus: the page's own, one it opened, or one of another tab of the app.
final ValueListenable<bool> appAttention = TabAttention(pageAttention);

/// The page's one [PageAttention]. It listens from its first use, which is before the listeners that hold the page's own `focus`
/// and `blur` back from those after them (`Shims`).
final pageAttention = PageAttention._();

/// Follows the focus over the page and the browser windows it opened.
final class PageAttention extends ValueNotifier<bool> {
  PageAttention._() : super(web.document.hasFocus()) {
    _listen(web.window);
    web.document.addEventListener(
      'visibilitychange',
      ((web.Event _) {
        if (web.document.hidden) _leave();
        _settle();
      }).toJS,
    );
  }

  /// Called each time one of the windows loses the focus, though it be to another one of the app or for a moment.
  final onLeft = <void Function()>{};

  void _leave() {
    for (final told in onLeft.toList()) {
      told();
    }
  }

  final _popups = <web.Window>[];
  Timer? _settling;

  /// Counts [popup] as a window of the app until it closes.
  void attach(web.Window popup) {
    _popups
      ..removeWhere((each) => each.closed)
      ..add(popup);
    _listen(popup);
    // A window that closes with the focus fires no `blur`.
    popup.addEventListener(
      'pagehide',
      ((web.Event _) {
        _leave();
        _settle();
      }).toJS,
    );
  }

  void _listen(web.Window window) {
    for (final type in ['focus', 'blur']) {
      window.addEventListener(
        type,
        ((web.Event event) {
          // An element's event passes here in the capture phase and moves no window; one a script makes is not the browser's.
          if (event.isTrusted && event.target.strictEquals(window).toDart) {
            if (type == 'blur') _leave();
            _settle();
          }
        }).toJS,
        true.toJS,
      );
    }
  }

  bool get _focused =>
      web.document.hasFocus() ||
      _popups.any((popup) => !popup.closed && popup.document.hasFocus());

  // The browser moves the focus from one window to the other in two steps, so a loss is read when they are over. A gain is told
  // at once: a hidden page's timers are slowed, and a key pressed meanwhile would find the field without the focus.
  void _settle() {
    _settling?.cancel();
    if (_focused) value = true;
    _settling = Timer(const Duration(milliseconds: 60), () {
      _settling = null;
      value = _focused;
    });
  }
}
