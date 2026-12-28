import 'now_playing.dart';

/// A system's media session, as `NowPlaying` tells it.
abstract interface class MediaSystem {
  /// Whether there is a session.
  bool get available;

  void show(PlayingInfo info, PlayingKeys keys);

  void position({
    required Duration at,
    required Duration? length,
    required double rate,
    required bool playing,
  });

  void clear();
}

/// Stands in for the platform's session in tests; null is the platform's own.
MediaSystem? debugMediaSystem;
