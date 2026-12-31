import 'package:clock/clock.dart';
import 'package:flutter/foundation.dart';

import '../timers/clock_timer.dart' show timeOfDay;

/// Runs an app's callback; an error of its is reported as Flutter reports one, and keeps nobody else from being told.
void contained(void Function() callback, String when) {
  try {
    callback();
  } on Object catch (error, stack) {
    FlutterError.reportError(
      FlutterErrorDetails(
        exception: error,
        stack: stack,
        library: 'caney',
        context: ErrorDescription(when),
      ),
    );
  }
}

/// The keys and the pointer of the app's own windows, heard while somebody listens.
abstract class AppTouches {
  final _told = <VoidCallback>[];
  DateTime _at = timeOfDay();
  Stopwatch _since = clock.stopwatch();
  bool _kept = false;

  /// Since the last touch, or since they are heard. By the time of day, which counts a sleep, and by a clock nobody sets back.
  Duration get untouchedFor {
    final byDay = timeOfDay().difference(_at), counted = _since.elapsed;
    return byDay > counted ? byDay : counted;
  }

  /// Hears them for good.
  void keep() {
    if (_kept) return;
    // It throws where Flutter's bindings are not there yet.
    listen(() {});
    _kept = true;
  }

  /// Calls [told] at each touch; the answer stops it.
  VoidCallback listen(VoidCallback told) {
    // Its own, should one function listen twice.
    void each() => told();
    if (_told.isEmpty) {
      _reset();
      begin();
    }
    _told.add(each);
    return () {
      if (_told.remove(each) && _told.isEmpty) end();
    };
  }

  void _reset() {
    _at = timeOfDay();
    _since = clock.stopwatch()..start();
  }

  @protected
  void begin();

  @protected
  void end();

  /// The person touched the app, in a way that is not heard here too.
  void touched() {
    _reset();
    for (final told in _told.toList()) {
      contained(told, 'while telling of a touch');
    }
  }
}
