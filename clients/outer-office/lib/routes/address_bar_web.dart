import 'dart:ui' show PlatformDispatcher, VoidCallback;
import 'dart:ui_web' show UrlStrategy, urlStrategy;

import 'address_bar.dart';

/// The page's address, written as the engine writes it (`#/missions`), where the engine has no
/// view of its own to keep it for.
AddressBar? addressBar() {
  final strategy = urlStrategy;
  if (strategy == null || PlatformDispatcher.instance.implicitView != null) {
    return null;
  }
  return _PageAddress(strategy);
}

class _PageAddress implements AddressBar {
  _PageAddress(this._strategy);

  final UrlStrategy _strategy;

  @override
  String get route => _strategy.getPath();

  @override
  void write(String route, {required bool replace}) => replace
      ? _strategy.replaceState(null, '', route)
      : _strategy.pushState(null, '', route);

  @override
  VoidCallback listen(VoidCallback changed) =>
      _strategy.addPopStateListener((_) => changed());
}
