import 'dart:io';

import 'package:flutter/foundation.dart';

import 'android_playing.dart';
import 'now_playing.dart';

/// Android's media session; none on the desktops and iOS.
AndroidPlaying? _session = Platform.isAndroid ? AndroidPlaying() : null;

/// Puts [session] in the place of the platform's, null for none; returns what undoes it.
@visibleForTesting
VoidCallback debugUseSession(AndroidPlaying? session) {
  final before = _session;
  _session = session;
  return () => _session = before;
}

bool get mediaAvailable => _session != null;

void mediaShow(PlayingInfo info, PlayingKeys keys) =>
    _session?.show(info, keys);

void mediaPosition({
  required Duration at,
  required Duration? length,
  required double rate,
  required bool playing,
}) => _session?.position(at: at, length: length, rate: rate, playing: playing);

void mediaClear() => _session?.clear();
