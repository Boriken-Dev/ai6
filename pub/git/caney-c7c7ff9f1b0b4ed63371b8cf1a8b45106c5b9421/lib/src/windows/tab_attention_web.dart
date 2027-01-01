import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'package:flutter/foundation.dart';
import 'package:web/web.dart' as web;

import '../web/served_base_web.dart' show servedBase;

/// Whether the person is at the app in any tab of the browser: [own] says it for this page and its windows, and the other pages of the
/// app, those of the same base address, say it to each other.
///
/// A page that is looked at holds a shared lock, which the browser takes back when the page goes, however it goes. It says so to the
/// others once it has it, and each of them then asks for the lock alone, which it gets when nobody is looked at any more. Where
/// there are no locks (a page that is not secure) only [own] counts.
final class TabAttention extends ValueNotifier<bool> {
  TabAttention(this.own) : super(own.value) {
    if (!web.window.navigator.has('locks')) {
      own.addListener(() => value = own.value);
      return;
    }
    own.addListener(_ownChanged);
    // A page that holds or waits for a lock is not kept in the back/forward cache.
    web.window
      ..addEventListener('pagehide', ((web.Event _) => _leave()).toJS)
      ..addEventListener(
        'pageshow',
        ((web.PageTransitionEvent event) {
          if (event.persisted) _enter();
        }).toJS,
      );
    _enter();
  }

  final ValueListenable<bool> own;
  final _name = 'caney:attended:${servedBase()?.path}';

  web.BroadcastChannel? _channel;
  Completer<void>? _held;
  web.AbortController? _waiting;
  Timer? _settling;
  bool _others = false;

  web.LockManager get _locks => web.window.navigator.locks;

  void _enter() {
    _channel = web.BroadcastChannel(_name)
      ..onmessage = ((web.Event _) => _otherCame()).toJS;
    _ownChanged();
    unawaited(_ask());
  }

  void _leave() {
    _channel?.close();
    _channel = null;
    _waiting?.abort();
    _waiting = null;
    _release();
    _others = false;
  }

  // Another page may have been looked at since before this one was there.
  Future<void> _ask() async {
    final held = (await _locks.query().toDart).held.toDart;
    if (held.any((lock) => lock.name == _name) && _held == null) _otherCame();
  }

  void _ownChanged() {
    if (own.value) {
      if (_channel != null) _hold();
    } else {
      _release();
    }
    _tell();
  }

  void _hold() {
    if (_held != null) return;
    final held = _held = Completer();
    _request(web.LockOptions(mode: 'shared'), () {
      if (!held.isCompleted) _channel?.postMessage(null);
      return held.future;
    });
  }

  void _release() {
    _held?.complete();
    _held = null;
  }

  void _otherCame() {
    _others = true;
    _tell();
    if (_waiting != null) return;
    final waiting = _waiting = web.AbortController();
    _request(web.LockOptions(signal: waiting.signal), () async {
      _waiting = null;
      _others = false;
      _tell();
    });
  }

  // An aborted request is an error of the browser's, and the end of one that is not wanted any more.
  void _request(web.LockOptions options, Future<void> Function() granted) =>
      unawaited(
        _locks
            .request(_name, options, ((JSAny? _) => granted().toJS).toJS)
            .toDart
            .then((_) {}, onError: (Object _) {}),
      );

  // The person goes from one page to the other in two steps, and between them nobody is looked at.
  void _tell() {
    _settling?.cancel();
    _settling = null;
    final now = own.value || _others;
    if (now) {
      value = true;
    } else if (value) {
      _settling = Timer(
        const Duration(milliseconds: 60),
        () => value = own.value || _others,
      );
    }
  }
}
