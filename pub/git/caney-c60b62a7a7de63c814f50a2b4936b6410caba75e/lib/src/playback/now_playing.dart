import 'package:flutter/foundation.dart';

import 'now_playing_io.dart'
    if (dart.library.js_interop) 'now_playing_web.dart';
import 'now_playing_system.dart';

/// What the system shows of what plays, and its keys: a browser's media session, or Android's. There is one per page or app, and
/// the last [show] wins.
///
/// Elsewhere [available] is false and every call does nothing. With a `PictureHost` whose element moves to a window of the app,
/// what is shown goes to that window's session and comes back with the element; a `PictureHost` is not needed.
abstract final class NowPlaying {
  static MediaSystem get _system => debugMediaSystem ?? const _PlatformMedia();

  /// Whether there is a media session to show on: a browser that has one, or Android.
  static bool get available => _system.available;

  /// Shows [info] and offers [keys], in place of what was shown: a key [keys] does not give is not offered any more. The position
  /// is told apart, by [position], and stays what it was last said to be: a new item needs a [position] call of its own (with a
  /// null length for a live stream).
  static void show(PlayingInfo info, PlayingKeys keys) =>
      _system.show(info, keys);

  /// Where what plays is, for the system's own progress bar: to say when it changes by a jump, a pause or another [rate], not every
  /// second. A [length] that is null or not above zero shows no position (a live stream); [at] is kept within 0 and [length]; a
  /// [rate] of 0 is told as paused, and one that is no number as 1.
  static void position({
    required Duration at,
    required Duration? length,
    double rate = 1,
    required bool playing,
  }) => _system.position(at: at, length: length, rate: rate, playing: playing);

  /// Takes off all that [show] and [position] put there, and frees the addresses of its pictures.
  static void clear() => _system.clear();
}

final class _PlatformMedia implements MediaSystem {
  const _PlatformMedia();

  @override
  bool get available => mediaAvailable;

  @override
  void show(PlayingInfo info, PlayingKeys keys) => mediaShow(info, keys);

  @override
  void position({
    required Duration at,
    required Duration? length,
    required double rate,
    required bool playing,
  }) => mediaPosition(at: at, length: length, rate: rate, playing: playing);

  @override
  void clear() => mediaClear();
}

/// The words and pictures of what plays.
final class PlayingInfo {
  /// [title] of [artist], in [collection] (an album, a series), with [pictures] of one thing in the sizes the app has.
  const PlayingInfo({
    required this.title,
    this.artist = '',
    this.collection = '',
    this.pictures = const [],
  });

  /// The name of what plays.
  final String title;

  /// Who made it; empty for none.
  final String artist;

  /// What it is part of; empty for none.
  final String collection;

  /// Its pictures, of which the system takes one.
  final List<PlayingPicture> pictures;
}

/// A picture of what plays: an address, or bytes.
final class PlayingPicture {
  /// The picture at [at], which the browser fetches by itself: with the page's cookies and no other sign-in. One that needs a key
  /// or a header is given as [PlayingPicture.bytes]. Android shows none of an address: other apps could read it.
  const PlayingPicture.address(Uri this.at) : bytes = null, type = null;

  /// The picture in [bytes], a file of the media [type] (`image/png`). caney makes the address the browser reads it at and frees it
  /// when another picture takes its place or at [NowPlaying.clear]. The same list given again keeps its address, so a changed
  /// picture is another list.
  const PlayingPicture.bytes(Uint8List this.bytes, {required String this.type})
    : at = null;

  /// The address; null for one of bytes. It may carry a ticket: caney puts it in no message.
  final Uri? at;

  /// The file's bytes; null for one at an address.
  final Uint8List? bytes;

  /// The media type of [bytes].
  final String? type;
}

/// The keys the system may offer for what plays. A null one is not offered: its button does not show, though a browser may still
/// pause and play a media element by itself.
final class PlayingKeys {
  /// The keys that have a callback are offered.
  const PlayingKeys({
    this.play,
    this.pause,
    this.stop,
    this.next,
    this.previous,
    this.skip,
    this.skipBack = const Duration(seconds: 10),
    this.skipForward = const Duration(seconds: 10),
    this.seek,
  });

  /// Play.
  final VoidCallback? play;

  /// Pause.
  final VoidCallback? pause;

  /// Stop.
  final VoidCallback? stop;

  /// The next item.
  final VoidCallback? next;

  /// The item before.
  final VoidCallback? previous;

  /// Skips by one of the app's two steps, [skipBack] back (negative) or [skipForward]; a step the browser asks for is not used.
  final void Function(Duration by)? skip;

  /// The app's step back, a length of time.
  final Duration skipBack;

  /// The app's step forward.
  final Duration skipForward;

  /// Goes to a place, as the system's progress bar is dragged.
  final void Function(Duration to)? seek;
}
