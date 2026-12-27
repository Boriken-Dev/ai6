import 'now_playing.dart';

/// Off the web there is no media session.
bool get mediaAvailable => false;

void mediaShow(PlayingInfo info, PlayingKeys keys) {}

void mediaPosition({
  required Duration at,
  required Duration? length,
  required double rate,
  required bool playing,
}) {}

void mediaClear() {}
