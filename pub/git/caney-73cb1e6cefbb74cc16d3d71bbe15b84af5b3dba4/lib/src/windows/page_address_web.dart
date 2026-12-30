import 'dart:js_interop';
import 'dart:ui' show PlatformDispatcher, VoidCallback;
import 'dart:ui_web' as ui_web;

import 'package:flutter/services.dart' show SystemNavigator;
import 'package:web/web.dart' as web;

import 'page_address.dart';

/// Whether Flutter's engine keeps the page's address: it does for its implicit view, which a page of views has not.
bool get engineKeepsAddress => PlatformDispatcher.instance.implicitView != null;

/// The page's address through its URL strategy; null where the app turned addresses off (a null strategy).
PageAddress? pageAddress() {
  final strategy = ui_web.urlStrategy;
  return strategy == null ? null : _StrategyAddress(strategy);
}

/// The Navigation API, where the browser has it.
@JS('navigation')
external _Navigation? get _navigation;

extension type _Navigation._(JSObject _) implements JSObject {
  external JSArray<_NavigationEntry> entries();
  external _NavigationEntry? get currentEntry;
  external _NavigationResult traverseTo(String key);
}

extension type _NavigationEntry._(JSObject _) implements JSObject {
  external String get key;
  external int get index;
}

extension type _NavigationResult._(JSObject _) implements JSObject {
  external _Promise get committed;
  external _Promise get finished;
}

extension type _Promise._(JSObject _) implements JSObject {
  @JS('catch')
  external void caught(JSFunction rejected);
}

extension type _Refusal._(JSObject _) implements JSObject {
  external String get name;
}

/// The keys of the history's entries up to the one shown; null where the
/// browser does not say.
List<String>? historyKeys() {
  final navigation = _navigation;
  final current = navigation?.currentEntry;
  if (navigation == null || current == null || current.index < 0) return null;
  final entries = navigation.entries().toDart;
  // Firefox goes on listing, first, what a full history has dropped, and
  // refuses a step to it.
  final gone = (entries.length - historyLength()).clamp(0, current.index);
  return [
    for (final entry in entries.sublist(gone, current.index + 1)) entry.key,
  ];
}

/// [PageAddress.go], by [strategy] or the app's own.
void stepHistory(int steps, String? key, [ui_web.UrlStrategy? strategy]) {
  final navigation = _navigation;
  if (key == null || navigation == null) {
    (strategy ?? ui_web.urlStrategy)?.go(steps);
    return;
  }
  // A browser may refuse the key of an entry it lists, as Chrome does in a tab
  // it restored. One that another step overtakes is rejected too: left alone.
  final result = navigation.traverseTo(key);
  result.committed.caught(
    ((_Refusal why) {
      if (why.name == 'InvalidStateError') {
        (strategy ?? ui_web.urlStrategy)?.go(steps);
      }
    }).toJS,
  );
  result.finished.caught(((JSAny? _) {}).toJS);
}

/// How many entries the page's history holds.
int historyLength() => web.window.history.length;

/// [historyLength] after what the engine was told before: it answers this call,
/// which changes nothing in a history it already keeps, in its turn.
Future<int> writtenHistoryLength() =>
    SystemNavigator.selectMultiEntryHistory().then((_) => historyLength());

/// The router's state in the entry shown, as Flutter's engine keeps it
/// (`{serialCount, state}`): it gives it on back and forward, not at the start.
Object? entryState() {
  final held = ui_web.urlStrategy?.getState();
  return held is Map && held.containsKey('serialCount') ? held['state'] : null;
}

final class _StrategyAddress implements PageAddress {
  _StrategyAddress(this._strategy);

  final ui_web.UrlStrategy _strategy;

  @override
  String get route => _strategy.getPath();

  @override
  Object? get state => _strategy.getState();

  @override
  int get length => historyLength();

  @override
  List<String>? get keys => historyKeys();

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

  @override
  void go(int steps, {String? key}) => stepHistory(steps, key, _strategy);
}
