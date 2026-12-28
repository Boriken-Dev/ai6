import 'package:flutter/foundation.dart';

import 'keep_awake_system.dart';
import 'now_playing.dart';
import 'now_playing_system.dart';

/// Stands in for the system's way to keep the screen on in a test, from when it is made until [dispose]; one at a time.
/// Make it before the app holds.
final class TestKeepAwake {
  /// With [available] false, a system with no way.
  TestKeepAwake({bool available = true}) {
    if (debugAwakeSystem != null) {
      throw StateError('A TestKeepAwake is in place already.');
    }
    debugAwakeSystem = _system = _TestAwake(available);
  }

  late final _TestAwake _system;

  /// Why the screen is held: the reason of each hold that is on, oldest first.
  List<String> get held => [for (final grip in _system.grips) grip.why];

  /// Whether the system keeps the screen on for what holds it. False: it lets every hold go, and takes none, until true.
  set keeps(bool keeps) {
    _system.keeps = keeps;
    for (final grip in [..._system.grips]) {
      grip.tell(keeps);
    }
  }

  /// Takes this stand-in away, and no newer one.
  void dispose() {
    if (identical(debugAwakeSystem, _system)) debugAwakeSystem = null;
  }
}

final class _TestAwake implements AwakeSystem {
  _TestAwake(this.available);

  @override
  final bool available;

  final grips = <_TestGrip>[];
  bool keeps = true;

  @override
  AwakeGrip grip(String why, ValueChanged<bool> tell) {
    final grip = _TestGrip(this, why, tell);
    grips.add(grip);
    tell(keeps);
    return grip;
  }
}

final class _TestGrip implements AwakeGrip {
  _TestGrip(this.system, this.why, this.tell);

  final _TestAwake system;
  final String why;
  final ValueChanged<bool> tell;

  @override
  void release() => system.grips.remove(this);
}

/// Stands in for the system's media session in a test, from when it is made until [dispose]; one at a time: what the app
/// told `NowPlaying`, and its keys for the test to press. Each press is a [StateError] where the app offers no such key.
final class TestNowPlaying {
  /// With [available] false, a system with no session.
  TestNowPlaying({bool available = true}) {
    if (debugMediaSystem != null) {
      throw StateError('A TestNowPlaying is in place already.');
    }
    debugMediaSystem = _system = _TestMedia(available);
  }

  late final _TestMedia _system;

  /// What is shown; null for nothing.
  PlayingInfo? get info => _system.info;

  /// The keys offered; null while nothing is shown.
  PlayingKeys? get keys => _system.keys;

  /// The position last said, as the app said it; null while nothing is shown or none was said.
  ({Duration at, Duration? length, double rate, bool playing})? get position =>
      _system.info == null ? null : _system.said;

  void play() => _offered(keys?.play, 'play')();

  void pause() => _offered(keys?.pause, 'pause')();

  void stop() => _offered(keys?.stop, 'stop')();

  void next() => _offered(keys?.next, 'next')();

  void previous() => _offered(keys?.previous, 'previous')();

  /// The app's step back, `PlayingKeys.skipBack`.
  void skipBack() => _offered(keys?.skip, 'skip')(-keys!.skipBack);

  /// The app's step forward, `PlayingKeys.skipForward`.
  void skipForward() => _offered(keys?.skip, 'skip')(keys!.skipForward);

  /// The person drags the system's progress bar to [to].
  void seek(Duration to) => _offered(keys?.seek, 'seek')(to);

  T _offered<T>(T? key, String name) =>
      key ?? (throw StateError('The app offers no $name key.'));

  /// Takes this stand-in away, and no newer one.
  void dispose() {
    if (identical(debugMediaSystem, _system)) debugMediaSystem = null;
  }
}

final class _TestMedia implements MediaSystem {
  _TestMedia(this.available);

  @override
  final bool available;

  PlayingInfo? info;
  PlayingKeys? keys;
  ({Duration at, Duration? length, double rate, bool playing})? said;

  @override
  void show(PlayingInfo info, PlayingKeys keys) {
    if (!available) return;
    this.info = info;
    this.keys = keys;
  }

  @override
  void position({
    required Duration at,
    required Duration? length,
    required double rate,
    required bool playing,
  }) {
    if (!available) return;
    said = (at: at, length: length, rate: rate, playing: playing);
  }

  @override
  void clear() {
    info = null;
    keys = null;
    said = null;
  }
}
