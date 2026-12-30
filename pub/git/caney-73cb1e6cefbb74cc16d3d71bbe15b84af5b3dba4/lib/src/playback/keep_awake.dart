import 'package:flutter/foundation.dart';

import 'keep_awake_io.dart' if (dart.library.js_interop) 'keep_awake_web.dart';
import 'keep_awake_system.dart';

/// Keeps the screen on until released: for a film, and for whatever else a person looks at without touching it (a comic, a book);
/// not for sound alone. Several holds are counted.
final class KeepAwake {
  KeepAwake._(String why) {
    final system = _system;
    if (system.available) _grip = system.grip(why, _tell);
  }

  static AwakeSystem get _system => debugAwakeSystem ?? platformAwake;

  /// Whether this platform has a way: a browser with `navigator.wakeLock`, which a page without https has not; Windows; macOS; a
  /// Linux with a session bus; Android.
  static bool get available => _system.available;

  /// Asks for the screen to stay on. [why] is what a system that shows the reason to the person says, cut to what that system
  /// takes; an empty one is an [ArgumentError], on every platform.
  static KeepAwake hold({required String why}) {
    if (why.isEmpty) {
      throw ArgumentError.value(why, 'why', 'must not be empty');
    }
    return KeepAwake._(why);
  }

  AwakeGrip? _grip;
  bool _released = false;
  final _active = ValueNotifier(false);

  /// Whether the screen is kept on for this hold now: false until the system says so, while a browser has let it go (no window of
  /// the app shows), after a refusal and after [release].
  ValueListenable<bool> get active => _active;

  /// Lets this hold go. Twice does nothing.
  void release() {
    if (_released) return;
    _released = true;
    _grip?.release();
    _active.value = false;
  }

  void _tell(bool active) {
    if (!_released) _active.value = active;
  }
}
