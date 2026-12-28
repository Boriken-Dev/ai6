import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

import '../web/view_document_web.dart';
import '../windows/web_views.dart' show sameObject;
import 'keep_awake_system.dart';

/// The browser's screen wake lock.
final AwakeSystem platformAwake = _WakeLocks();

/// One window of the app, and its lock.
final class _Screen {
  _Screen(this.window);

  final web.Window window;
  web.WakeLockSentinel? lock;
  bool asking = false;

  /// The window showed again while a request was on its way.
  bool again = false;

  late final JSFunction onVisibility;
  late final JSFunction onPagehide;

  bool get holds => lock != null && !lock!.released;
}

/// A browser gives a lock to a document that shows, and takes it back when that document hides. So each window of the app holds one
/// of its own while it shows: a window in front of a hidden page keeps the screen on by its own, which the page cannot ask for.
/// All holds share these.
final class _WakeLocks with WidgetsBindingObserver implements AwakeSystem {
  final _holds = <_Hold>{};
  final _screens = <_Screen>[];

  @override
  bool get available =>
      web.window.isSecureContext &&
      (web.window.navigator as JSObject).has('wakeLock');

  @override
  AwakeGrip grip(String why, ValueChanged<bool> tell) {
    final held = _Hold(this, tell);
    if (_holds.isEmpty) {
      WidgetsFlutterBinding.ensureInitialized().addObserver(this);
    }
    _holds.add(held);
    _follow();
    _screens.toList().forEach(_ask);
    tell(_active);
    return held;
  }

  void release(_Hold held) {
    if (!_holds.remove(held) || _holds.isNotEmpty) return;
    WidgetsBinding.instance.removeObserver(this);
    for (final screen in _screens.toList()) {
      final lock = screen.lock;
      screen.lock = null;
      if (lock != null) _letGo(lock);
      // One with a request on its way stays until that is answered, so that a new hold does not ask again.
      if (!screen.asking) _leave(screen);
    }
  }

  // The engine says so as a view comes and goes.
  @override
  void didChangeMetrics() {
    _follow().forEach(_ask);
    _tell();
  }

  /// Watches the page and each window a view is drawn in, and no other; returns those new.
  List<_Screen> _follow() {
    final now = [
      web.window,
      for (final view in WidgetsBinding.instance.platformDispatcher.views)
        ?documentOfView(view.viewId)?.defaultView,
    ];
    for (final screen in _screens.toList()) {
      if (!now.any((each) => sameObject(each, screen.window))) _leave(screen);
    }
    final added = <_Screen>[];
    for (final window in now) {
      if (window.closed) continue;
      if (_screens.any((each) => sameObject(each.window, window))) continue;
      final screen = _Screen(window);
      screen.onVisibility = ((web.Event _) {
        if (screen.asking) screen.again = true;
        _ask(screen);
        _tell();
      }).toJS;
      screen.onPagehide = ((web.Event _) {
        // The page's own comes back from the browser's memory and says it shows; a window of the app does not.
        if (sameObject(window, web.window)) return;
        _leave(screen);
        _tell();
      }).toJS;
      window.document.addEventListener('visibilitychange', screen.onVisibility);
      window.addEventListener('pagehide', screen.onPagehide);
      _screens.add(screen);
      added.add(screen);
    }
    return added;
  }

  void _leave(_Screen screen) {
    _screens.remove(screen);
    final lock = screen.lock;
    screen.lock = null;
    if (lock != null) _letGo(lock);
    try {
      screen.window.document.removeEventListener(
        'visibilitychange',
        screen.onVisibility,
      );
      screen.window.removeEventListener('pagehide', screen.onPagehide);
    } on Object {
      // A window that is closed may not be there to ask.
    }
  }

  // While a window of the app shows, the page's own document says it is visible though it is not (`Shims`): the browser refuses
  // the request then, and the window's lock is the one that holds.
  void _ask(_Screen screen) {
    if (_holds.isEmpty || screen.asking || screen.holds) return;
    if (screen.window.closed ||
        screen.window.document.visibilityState != 'visible') {
      return;
    }
    screen.asking = true;
    screen.again = false;
    unawaited(_request(screen));
  }

  Future<void> _request(_Screen screen) async {
    web.WakeLockSentinel? lock;
    try {
      // The window's own navigator: its document is the one that must show.
      lock = await screen.window.navigator.wakeLock.request('screen').toDart;
    } on Object {
      // Refused (a battery saver, a window that hid meanwhile): not active, and asked again as the window shows.
    }
    screen.asking = false;
    if (_holds.isEmpty || !_screens.contains(screen)) {
      if (lock != null) _letGo(lock);
      if (_holds.isEmpty) _leave(screen);
      return;
    }
    if (lock != null && !lock.released) {
      screen.lock = lock;
      lock.addEventListener('release', ((web.Event _) => _tell()).toJS);
    }
    if (screen.again) _ask(screen);
    _tell();
  }

  void _letGo(web.WakeLockSentinel lock) {
    try {
      unawaited(
        lock.release().toDart.then<void>((_) {}, onError: (Object _) {}),
      );
    } on Object {
      // Its window is gone, and the lock with it.
    }
  }

  bool get _active => _screens.any((screen) => screen.holds);

  void _tell() {
    final active = _active;
    for (final held in _holds.toList()) {
      held.tell(active);
    }
  }
}

final class _Hold implements AwakeGrip {
  _Hold(this._locks, this.tell);

  final _WakeLocks _locks;
  final ValueChanged<bool> tell;

  @override
  void release() => _locks.release(this);
}
