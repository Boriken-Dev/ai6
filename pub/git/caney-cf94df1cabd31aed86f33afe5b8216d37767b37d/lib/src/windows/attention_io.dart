import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

import 'app_life.dart';
import 'session_lock.dart';

/// Whether any window of the app has the keyboard focus, from the app's lifecycle, which a desktop engine keeps for all its windows
/// together, and false while the person's session is locked or no window is on the screen. True until the platform has said anything.
ValueListenable<bool> get appAttention => _attention;

final _attention = LifecycleAttention(platformSessionLock());

/// The lifecycle's answer, and the session lock's where there is one: read each time [value] is read, and watched by a slow timer
/// only while somebody listens and a window claims the focus.
final class LifecycleAttention extends ChangeNotifier
    with WidgetsBindingObserver
    implements ValueListenable<bool> {
  LifecycleAttention(this._lock, {this.every = const Duration(seconds: 2)}) {
    _told = value;
    WidgetsBinding.instance.addObserver(this);
    appLife.unseen.addListener(_tell);
  }

  final SessionLock? _lock;

  /// How often the lock is looked at while a window claims the focus and somebody listens.
  final Duration every;

  late bool _told;
  Timer? _timer;

  bool get _resumed =>
      (WidgetsBinding.instance.lifecycleState ?? AppLifecycleState.resumed) ==
      AppLifecycleState.resumed;

  @override
  bool get value =>
      _resumed && !appLife.unseen.value && !(_lock?.locked ?? false);

  void _tell() {
    if (value == _told) return;
    _told = value;
    notifyListeners();
  }

  void _watch() {
    final wanted = _lock != null && hasListeners && _resumed;
    if (!wanted) {
      _timer?.cancel();
      _timer = null;
    } else {
      _timer ??= Timer.periodic(every, (_) => _tell());
    }
  }

  @override
  void addListener(VoidCallback listener) {
    super.addListener(listener);
    _watch();
  }

  @override
  void removeListener(VoidCallback listener) {
    super.removeListener(listener);
    _watch();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    _tell();
    _watch();
  }

  @override
  void dispose() {
    _timer?.cancel();
    appLife.unseen.removeListener(_tell);
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }
}
