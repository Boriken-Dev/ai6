import 'dart:js_interop';
import 'dart:js_interop_unsafe';
import 'dart:typed_data';

import 'package:web/web.dart' as web;

import '../windows/web_views.dart' show sameObject;
import 'now_playing.dart';

/// What [mediaPosition] said last, and the time since.
final class _Position {
  _Position(this.at, this.length, this.rate, this.playing);

  final Duration at;
  final Duration? length;
  final double rate;
  final bool playing;
  final since = Stopwatch()..start();
}

PlayingInfo? _info;
PlayingKeys? _keys;
_Position? _position;

/// The window whose media session is written to: the page's, or the one a picture's element moved to.
web.Window _window = web.window;

/// The elements that are out of the page, in the order they left: the window of the last has the session.
final _out = <web.Element>[];

/// The addresses made for pictures of bytes, until they are shown no more.
final _addresses = <(Uint8List, String), String>{};

bool _has(web.Window window) =>
    (window.navigator as JSObject).has('mediaSession') &&
    (window as JSObject).has('MediaMetadata');

bool get mediaAvailable => _has(web.window);

void mediaShow(PlayingInfo info, PlayingKeys keys) {
  if (!mediaAvailable) return;
  _info = info;
  _keys = keys;
  _quietly(() {
    final session = _window.navigator.mediaSession;
    session.metadata = _metadata(info);
    _offer(session, keys);
  });
  _free(keep: info.pictures);
}

void mediaPosition({
  required Duration at,
  required Duration? length,
  required double rate,
  required bool playing,
}) {
  if (!mediaAvailable) return;
  final position = _position = _Position(at, length, rate, playing);
  _quietly(() => _tell(position, at));
}

void mediaClear() {
  if (_info == null && _position == null) return;
  _strip(_window);
  _info = null;
  _keys = null;
  _position = null;
  _free();
}

/// A picture's element went from one window's document to another's: the session goes with it. One that comes back to the page
/// leaves the session to the last still out.
void pictureCrossed(web.Element element) {
  final window = element.ownerDocument?.defaultView;
  if (window == null || sameObject(window, web.window)) {
    pictureGone(element);
  } else {
    _out.removeWhere((each) => sameObject(each, element));
    _out.add(element);
    _moveTo(window);
  }
}

/// [element] is no picture any more, or is back in the page.
void pictureGone(web.Element element) {
  final before = _out.length;
  _out.removeWhere((each) => sameObject(each, element));
  // With one that was not out, a session is where it was.
  if (_out.length == before) return;
  _moveTo(
    _out.isEmpty
        ? web.window
        : _out.last.ownerDocument?.defaultView ?? web.window,
  );
}

void _moveTo(web.Window window) {
  if (sameObject(window, _window)) return;
  final before = _window;
  _window = window;
  final info = _info;
  final position = _position;
  // With nothing shown, a session is the app's own.
  if (info == null && position == null) return;
  _strip(before);
  _quietly(() {
    final session = _window.navigator.mediaSession;
    if (info != null) {
      session.metadata = _metadata(info);
      _offer(session, _keys);
    }
    if (position != null) {
      // Where it is by now, at the rate it was said to play.
      final moving = position.playing && position.rate.isFinite;
      _tell(
        position,
        moving
            ? position.at + position.since.elapsed * position.rate
            : position.at,
      );
    }
  });
}

/// A window that is closing may refuse a call, and a browser may lack one: what cannot be shown is left out.
void _quietly(void Function() call) {
  try {
    if (_has(_window)) call();
  } on Object {
    // Nothing is said of it: a message could carry a picture's address.
  }
}

void _strip(web.Window window) {
  try {
    final session = window.navigator.mediaSession;
    session.metadata = null;
    _offer(session, null);
    session.playbackState = 'none';
    session.setPositionState();
  } on Object {
    // The window is gone.
  }
}

/// The metadata of [info], made by the class of the window that is given it.
web.MediaMetadata _metadata(PlayingInfo info) {
  final make = (_window as JSObject)['MediaMetadata']! as JSFunction;
  web.MediaMetadata build(List<web.MediaImage> artwork) =>
      make.callAsConstructor<web.MediaMetadata>(
        web.MediaMetadataInit(
          title: info.title,
          artist: info.artist,
          album: info.collection,
          artwork: artwork.toJS,
        ),
      );
  bool takes(web.MediaImage image) {
    try {
      build([image]);
      return true;
    } on Object {
      return false;
    }
  }

  final images = [for (final picture in info.pictures) _image(picture)];
  try {
    return build(images);
  } on Object {
    // The browser refuses the address of one: each is offered alone, to leave that one out.
    return build(images.where(takes).toList());
  }
}

web.MediaImage _image(PlayingPicture picture) {
  final at = picture.at;
  if (at != null) return web.MediaImage(src: at.toString());
  final bytes = picture.bytes!;
  final type = picture.type!;
  return web.MediaImage(
    src: _addresses.putIfAbsent(
      (bytes, type),
      () => web.URL.createObjectURL(
        web.Blob(<JSAny>[bytes.toJS].toJS, web.BlobPropertyBag(type: type)),
      ),
    ),
    type: type,
  );
}

void _free({List<PlayingPicture> keep = const []}) {
  final kept = {
    for (final picture in keep)
      if (picture.bytes != null) (picture.bytes!, picture.type!),
  };
  _addresses.removeWhere((picture, address) {
    if (kept.contains(picture)) return false;
    web.URL.revokeObjectURL(address);
    return true;
  });
}

/// Gives [session] a handler for each key of [keys] and none for the rest.
void _offer(web.MediaSession session, PlayingKeys? keys) {
  void Function(JSObject)? press(void Function()? key) =>
      key == null ? null : (_) => key();
  final skip = keys?.skip;
  final seek = keys?.seek;
  final handlers = <String, void Function(JSObject)?>{
    'play': press(keys?.play),
    'pause': press(keys?.pause),
    'stop': press(keys?.stop),
    'previoustrack': press(keys?.previous),
    'nexttrack': press(keys?.next),
    'seekbackward': skip == null ? null : (_) => skip(-keys!.skipBack),
    'seekforward': skip == null ? null : (_) => skip(keys!.skipForward),
    'seekto': seek == null
        ? null
        : (details) {
            final to = (details['seekTime'] as JSNumber?)?.toDartDouble;
            if (to != null && to.isFinite) seek(_duration(to));
          },
  };
  for (final MapEntry(key: action, value: handler) in handlers.entries) {
    try {
      session.setActionHandler(action, handler?.toJS);
    } on Object {
      // A browser refuses an action it does not know.
    }
  }
}

Duration _duration(double seconds) =>
    Duration(microseconds: (seconds * 1e6).round());

double _seconds(Duration duration) => duration.inMicroseconds / 1e6;

/// Tells the session [position] with the place [at], in values a browser takes: it throws for a length or a place below zero or no
/// number, for a place past the length and for a rate of 0.
void _tell(_Position position, Duration at) {
  final session = _window.navigator.mediaSession;
  final rate = position.rate.isFinite && position.rate != 0
      ? position.rate
      : 1.0;
  session.playbackState = position.playing && position.rate != 0
      ? 'playing'
      : 'paused';
  final length = position.length;
  if (length == null || length <= Duration.zero) {
    session.setPositionState();
    return;
  }
  final place = at.isNegative
      ? Duration.zero
      : at > length
      ? length
      : at;
  session.setPositionState(
    web.MediaPositionState(
      duration: _seconds(length),
      position: _seconds(place),
      playbackRate: rate,
    ),
  );
}
