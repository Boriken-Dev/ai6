import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import '../files/macos_plugin.dart' show macWindowOfView;
import 'main_show.dart';

/// macOS, through caney's plug-in (`macos/caney/Sources/caney/CaneyMainWindow.swift`) over the `caney/window` channel. Each call names the
/// window by the address of its `NSWindow`; the plug-in calls `wanted`.
final class MacMainShow implements MainShow {
  static const _channel = MethodChannel('caney/window');

  Future<Object?> _call(String method, int view) async {
    final window = macWindowOfView(view);
    if (window == 0) return null;
    try {
      return await _channel.invokeMethod<Object?>(method, window);
    } on MissingPluginException {
      debugPrint(
        'caney: the main window is not hidden or raised: this app was built without caney\'s macOS plug-in.',
      );
      return null;
    }
  }

  @override
  void holdBack(int view) => _call('holdBack', view);

  @override
  void show(int view, {required bool minimized}) =>
      _call(minimized ? 'minimize' : 'show', view);

  @override
  void hide(int view) => _call('hide', view);

  @override
  bool minimize(int view) {
    _call('minimize', view);
    return true;
  }

  @override
  Future<bool> raise(int view, String? token) async =>
      await _call('raise', view) == true;

  @override
  void listen(void Function() wanted) =>
      _channel.setMethodCallHandler((call) async {
        if (call.method == 'wanted') wanted();
      });

  // Nothing says by whom; caney knows its own.
  @override
  bool isMinimizedByPerson(int view) => true;

  // Ordered out it would stay in the Dock.
  @override
  bool get unminimizesToHide => true;

  @override
  void dispose() => _channel.setMethodCallHandler(null);
}
