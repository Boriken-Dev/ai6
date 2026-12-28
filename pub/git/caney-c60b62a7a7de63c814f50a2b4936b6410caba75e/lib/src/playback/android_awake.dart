import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'keep_awake_system.dart';

/// Android, through caney's plug-in (`android/src/main/java/dev/boriken/caney/CaneyPlugin.java`) over the `caney/awake` channel:
/// `hold` with whether the screen is to stay on, and the plug-in calls `active` with whether the app's window asks for it.
///
/// It is a view in the window that asks for the screen, which counts only while the window shows. All holds share it.
final class AndroidAwake with WidgetsBindingObserver implements AwakeSystem {
  static const _channel = MethodChannel('caney/awake');

  final _holds = <_Hold>{};
  bool _asked = false;

  @override
  bool get available => true;

  @override
  AwakeGrip grip(String why, ValueChanged<bool> tell) {
    final held = _Hold(this, tell);
    _holds.add(held);
    if (_holds.length == 1) {
      WidgetsFlutterBinding.ensureInitialized().addObserver(this);
      _channel.setMethodCallHandler(_heard);
      unawaited(_hold(true));
    }
    tell(_active);
    return held;
  }

  void _release(_Hold held) {
    if (!_holds.remove(held) || _holds.isNotEmpty) return;
    WidgetsBinding.instance.removeObserver(this);
    _asked = false;
    unawaited(_hold(false));
  }

  Future<void> _hold(bool on) async {
    try {
      await _channel.invokeMethod<void>('hold', on);
    } on Object {
      // An app built without the plug-in: the screen sleeps as it would, and no hold is active.
    }
  }

  Future<void> _heard(MethodCall call) async {
    if (call.method != 'active') throw MissingPluginException();
    _asked = _holds.isNotEmpty && call.arguments == true;
    _tell();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) => _tell();

  bool get _active =>
      _asked &&
      switch (WidgetsBinding.instance.lifecycleState) {
        null || AppLifecycleState.resumed || AppLifecycleState.inactive => true,
        _ => false,
      };

  void _tell() {
    final active = _active;
    for (final held in _holds.toList()) {
      held.tell(active);
    }
  }
}

final class _Hold implements AwakeGrip {
  _Hold(this._system, this.tell);

  final AndroidAwake _system;
  final ValueChanged<bool> tell;

  @override
  void release() => _system._release(this);
}
