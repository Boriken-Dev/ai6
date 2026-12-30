import 'dart:async';
import 'dart:ui' show AppExitResponse;

import 'package:flutter/widgets.dart';

import '../main_view.dart';
import 'app_life.dart';
import 'main_end_io.dart' if (dart.library.js_interop) 'main_end_web.dart';

/// What is still to be done as the app ends in good order: Cmd+Q, the last window of a runner's, the main window made in Dart, or a runner's
/// main window on Windows with others open.
final appEnd = AppEnd._();

final class AppEnd with WidgetsBindingObserver {
  AppEnd._();

  final _works = <Future<void> Function(), void Function()?>{};
  final _onceSure = <Future<void> Function()>{};
  void Function()? _unwatch, _lastly;

  /// [atOnce] is [work] where nothing can be waited for: as the session or the engine ends. With [onceSure], [work] is left while the
  /// end may still be refused: for what the person would see undone in an app that goes on.
  void add(
    Future<void> Function() work, {
    void Function()? atOnce,
    bool onceSure = false,
  }) {
    if (_works.isEmpty) WidgetsBinding.instance.addObserver(this);
    _works[work] = atOnce;
    if (onceSure) {
      _onceSure.add(work);
    } else {
      _onceSure.remove(work);
    }
    if (atOnce == null) return;
    _unwatch ??= watchMainEnd(settleAtOnce);
    watchEngineEnd(engineEnds);
  }

  void remove(Future<void> Function() work) {
    if (!_works.containsKey(work)) return;
    _works.remove(work);
    _onceSure.remove(work);
    if (_works.values.every((atOnce) => atOnce == null)) {
      _unwatch?.call();
      _unwatch = null;
    }
    if (_works.isEmpty) WidgetsBinding.instance.removeObserver(this);
  }

  /// Does it now, for a second at most: the person waits. With [mayBeRefused], what waits for a sure end is left.
  Future<void> settle({bool mayBeRefused = false}) async {
    if (_works.isEmpty) return;
    await Future.wait([
      for (final work in _works.keys.toList())
        if (!mayBeRefused || !_onceSure.contains(work)) work(),
    ]).timeout(const Duration(seconds: 1), onTimeout: () => const []);
  }

  /// What cannot wait, done now, and once however many ask for it.
  void settleAtOnce() {
    for (final MapEntry(key: work, value: atOnce) in _works.entries.toList()) {
      if (atOnce == null) continue;
      _works[work] = null;
      atOnce();
    }
  }

  /// For an `atOnce`: [end] runs at the engine's end, after all else, for one that ends the process.
  void lastly(void Function() end) => _lastly = end;

  /// The engine is ending, whatever ended it: [settleAtOnce], then what [lastly] was given.
  void engineEnds() {
    settleAtOnce();
    final end = _lastly;
    _lastly = null;
    end?.call();
  }

  @override
  Future<AppExitResponse> didRequestAppExit() async {
    // It comes last where the app quits by caney.
    if (appLife.isOwnRound) return AppExitResponse.exit;
    mainEndsAsked++;
    try {
      // Flutter asks everyone, also after one has refused.
      await settle(mayBeRefused: true);
    } finally {
      mainEndsAsked--;
    }
    return AppExitResponse.exit;
  }
}
