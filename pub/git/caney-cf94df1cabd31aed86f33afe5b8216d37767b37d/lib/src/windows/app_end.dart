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
  void Function()? _unwatch;

  /// [atOnce] is [work] where nothing can be waited for: as a window is destroyed.
  void add(Future<void> Function() work, {void Function()? atOnce}) {
    if (_works.isEmpty) WidgetsBinding.instance.addObserver(this);
    _works[work] = atOnce;
    if (atOnce != null) _unwatch ??= watchMainEnd(settleAtOnce);
  }

  void remove(Future<void> Function() work) {
    if (!_works.containsKey(work)) return;
    _works.remove(work);
    if (_works.values.every((atOnce) => atOnce == null)) {
      _unwatch?.call();
      _unwatch = null;
    }
    if (_works.isEmpty) WidgetsBinding.instance.removeObserver(this);
  }

  /// Does it now, for a second at most: the person waits.
  Future<void> settle() async {
    if (_works.isEmpty) return;
    await Future.wait([for (final work in _works.keys.toList()) work()])
        .timeout(const Duration(seconds: 1), onTimeout: () => const []);
  }

  void settleAtOnce() {
    for (final atOnce in _works.values.toList()) {
      atOnce?.call();
    }
  }

  @override
  Future<AppExitResponse> didRequestAppExit() async {
    // It comes last where the app quits by caney.
    if (appLife.isOwnRound) return AppExitResponse.exit;
    mainEndsAsked++;
    try {
      await settle();
    } finally {
      mainEndsAsked--;
    }
    return AppExitResponse.exit;
  }
}
