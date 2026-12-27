import 'dart:async';

import 'package:flutter/foundation.dart';

import 'app_life.dart';
import 'main_show.dart';
import 'main_show_io.dart'
    if (dart.library.js_interop) 'main_show_web.dart'
    as platform;
import 'main_window.dart';

/// Stands in for the system in caney's own tests.
@visibleForTesting
MainShow? mainShowForTesting;

/// How long a window that starts hidden waits to be told that the person can get it back ([AppLife.reachable]), before it is minimised.
const reachPatience = Duration(seconds: 10);

/// The main window, on the screen or away.
///
/// Away is what the person or the app asked for: the window is hidden where the person can get it back without it, minimised elsewhere, and it
/// goes from one to the other as that changes, until somebody has the window back.
final class MainKeeper implements MainWindowHandle {
  MainKeeper({
    required this.view,
    required this.isMinimized,
    required this.minimizeWindow,
    required bool startShown,
  }) {
    _show.listen(() {
      if (!_shown.value) show();
    });
    appLife
      ..main = this
      ..reachable.addListener(_settle);
    if (startShown) return;
    _show.holdBack(view);
    _shown.value = false;
    _away = true;
    if (appLife.reachable.value != true) {
      _patience = Timer(reachPatience, () {
        _patience = null;
        _settle();
      });
    }
  }

  final int view;
  final bool Function() isMinimized;
  final void Function() minimizeWindow;
  final MainShow _show = mainShowForTesting ?? platform.createMainShow();
  final _shown = ValueNotifier(true);
  final _whenShown = <void Function()>[];
  Timer? _patience;
  bool _away = false, _gone = false;

  // Whether caney minimised it, and whether the system said so: Wayland does not.
  bool _minimized = false, _saysMinimized = false;

  @override
  ValueListenable<bool> get shown => _shown;

  /// Whether it is closed.
  bool get isGone => _gone;

  /// Runs [work] now, or once a window that started hidden is on the screen. One that is minimised is not.
  void whenShown(void Function() work) =>
      _shown.value ? work() : _whenShown.add(work);

  void _settle() {
    if (!_away || _gone) return;
    if (appLife.reachable.value == true) {
      _patience?.cancel();
      _patience = null;
      if (!_shown.value) return;
      // The person took it back meanwhile.
      if (!isMinimized()) {
        _away = false;
        return;
      }
      _show.hide(view);
      _shown.value = false;
    } else if (!_shown.value &&
        (appLife.reachable.value == false || _patience == null)) {
      _patience?.cancel();
      _patience = null;
      _showMinimized();
    }
  }

  void _back() {
    _shown.value = true;
    _minimized = _saysMinimized = false;
    for (final work in _whenShown.toList()) {
      work();
    }
    _whenShown.clear();
  }

  // What waits in [_whenShown] waits on: maximising would put the window on the screen.
  void _showMinimized() {
    _show.show(view, minimized: true);
    _shown.value = true;
    _minimized = true;
    _saysMinimized = isMinimized();
  }

  void _minimize() {
    if (!_show.minimize(view)) minimizeWindow();
    _minimized = true;
    _saysMinimized = isMinimized();
  }

  /// The window says that something of it changed.
  void changed() {
    if (_gone || !_shown.value) return;
    if (isMinimized()) {
      _saysMinimized = true;
    } else if (_saysMinimized) {
      _back();
    }
  }

  void _taken() {
    _away = false;
    _patience?.cancel();
    _patience = null;
  }

  @override
  void show() {
    if (_gone) return;
    _taken();
    if (_shown.value && !_minimized && !isMinimized()) return;
    _show.show(view, minimized: false);
    _back();
  }

  @override
  void hide() {
    if (_gone || !_shown.value) return;
    _away = true;
    if (appLife.reachable.value == true) {
      _show.hide(view);
      _shown.value = false;
    } else {
      _minimize();
    }
  }

  @override
  void minimize() {
    if (_gone) return;
    _taken();
    _shown.value ? _minimize() : _showMinimized();
  }

  @override
  Future<bool> raise({String? token}) async {
    if (_gone) return false;
    _taken();
    final raised = _show.raise(view, token);
    _back();
    try {
      return await raised.timeout(
        const Duration(seconds: 2),
        onTimeout: () => false,
      );
    } on Object {
      return false;
    }
  }

  /// The window is closed, and the app may go on.
  void gone() {
    if (_gone) return;
    dispose();
    _shown.value = false;
  }

  void dispose() {
    if (_gone) return;
    _gone = true;
    _taken();
    _whenShown.clear();
    _show.dispose();
    appLife.reachable.removeListener(_settle);
    if (appLife.main == this) appLife.main = null;
  }
}
