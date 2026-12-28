import 'dart:async';
import 'dart:io' show Platform;

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

import 'app_life.dart';
import 'session_lock.dart';
import 'win32_foreground.dart';

/// Whether the app has the keyboard, and false while its session is locked or no window is on the screen.
ValueListenable<bool> get appAttention => _attention;

final _attention = LifecycleAttention(
  platformSessionLock(),
  foreground:
      Platform.isWindows && !Platform.environment.containsKey('FLUTTER_TEST')
      ? ownsForegroundWindow
      : null,
);

/// Foreground ownership where available, with the lifecycle as a fallback.
final class LifecycleAttention extends ChangeNotifier
    with WidgetsBindingObserver
    implements ValueListenable<bool> {
  LifecycleAttention(
    this._lock, {
    this._foreground,
    this.every = const Duration(seconds: 2),
  }) {
    _told = value;
    WidgetsBinding.instance.addObserver(this);
    appLife.unseen.addListener(_changed);
  }

  final SessionLock? _lock;
  final bool? Function()? _foreground;

  /// How often foreground ownership and the session lock are checked while somebody listens.
  final Duration every;

  late bool _told;
  bool? _ownsForeground;
  Timer? _timer;

  AppLifecycleState get _state =>
      WidgetsBinding.instance.lifecycleState ?? AppLifecycleState.resumed;

  bool get _resumed => _state == AppLifecycleState.resumed;

  @override
  bool get value {
    // A minimized window may stay the one in front. Behind a file dialog of the app the state is `inactive`.
    if (appLife.unseen.value ||
        !(_resumed || _state == AppLifecycleState.inactive)) {
      return false;
    }
    // Windows may have no foreground window for a moment during a change.
    _ownsForeground = _foreground?.call() ?? _ownsForeground;
    return (_ownsForeground ?? _resumed) && !(_lock?.locked ?? false);
  }

  void _tell() {
    final next = value;
    if (next == _told) return;
    _told = next;
    notifyListeners();
  }

  void _watch() {
    final wanted =
        hasListeners &&
        !appLife.unseen.value &&
        (_foreground != null || (_lock != null && _resumed));
    if (!wanted) {
      _timer?.cancel();
      _timer = null;
    } else {
      _timer ??= Timer.periodic(every, (_) => _tell());
    }
  }

  @override
  void addListener(VoidCallback listener) {
    if (!hasListeners) _told = value;
    super.addListener(listener);
    _watch();
  }

  @override
  void removeListener(VoidCallback listener) {
    super.removeListener(listener);
    _watch();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) => _changed();

  void _changed() {
    _tell();
    _watch();
  }

  @override
  void dispose() {
    _timer?.cancel();
    appLife.unseen.removeListener(_changed);
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }
}
