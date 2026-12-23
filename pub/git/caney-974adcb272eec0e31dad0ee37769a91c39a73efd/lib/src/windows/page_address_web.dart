import 'dart:ui' show PlatformDispatcher, VoidCallback;
import 'dart:ui_web' as ui_web;

import 'page_address.dart';

/// Whether Flutter's engine keeps the page's address: it does for its implicit view, which a page of views has not.
bool get engineKeepsAddress => PlatformDispatcher.instance.implicitView != null;

/// The page's address through its URL strategy; null where the app turned addresses off (a null strategy).
PageAddress? pageAddress() {
  final strategy = ui_web.urlStrategy;
  return strategy == null ? null : _StrategyAddress(strategy);
}

final class _StrategyAddress implements PageAddress {
  _StrategyAddress(this._strategy);

  final ui_web.UrlStrategy _strategy;

  @override
  String get route => _strategy.getPath();

  @override
  Object? get state => _strategy.getState();

  // The title is ignored by browsers; the engine passes 'flutter'.
  @override
  void push(Object? state, String route) =>
      _strategy.pushState(state, 'flutter', route);

  @override
  void replace(Object? state, String route) =>
      _strategy.replaceState(state, 'flutter', route);

  @override
  VoidCallback listen(VoidCallback popped) =>
      _strategy.addPopStateListener((_) => popped());
}
