import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import '../files/macos_plugin.dart' show macWindowOfView;
import '../windows/seam.dart' show QuickView;
import 'quick_show.dart';

/// macOS, through caney's plug-in (`macos/caney/Sources/caney/CaneyQuickWindow.swift`) over the `caney/quick` channel. Each call names the window by
/// the address of its `NSWindow`.
final class MacQuickShow implements QuickShow {
  /// [lost] is called as the one that is open loses the keyboard: on macOS Flutter's controller does not say so.
  MacQuickShow(void Function() lost) {
    _channel.setMethodCallHandler((call) async {
      if (call.method == 'lost') lost();
    });
  }

  static const _channel = MethodChannel('caney/quick');

  Future<Object?> _call(
    String method,
    QuickView view, [
    Map<String, Object?> more = const {},
  ]) async {
    final window = macWindowOfView(view.view);
    if (window == 0) return null;
    try {
      return await _channel.invokeMethod<Object?>(method, {
        'window': window,
        ...more,
      });
    } on MissingPluginException {
      debugPrint(
        'caney: no quick window: this app was built without caney\'s macOS plug-in.',
      );
      return null;
    }
  }

  @override
  bool get hiddenCounts => false;

  @override
  bool get locked => false;

  static Map<String, Object?> _sized(Size size) => {
    'width': size.width,
    'height': size.height,
  };

  @override
  void prepare(QuickView view) => _call('prepare', view);

  @override
  Future<bool> open(QuickView view, Size size, String? token) async =>
      await _call('open', view, _sized(size)) == true;

  @override
  void resize(QuickView view, Size size) => _call('resize', view, _sized(size));

  @override
  Future<void> close(QuickView view, {required bool giveBack}) =>
      _call('close', view, {'giveBack': giveBack});
}
