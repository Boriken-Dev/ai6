import 'dart:async';

import 'package:clock/clock.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'now_playing.dart';

/// Android's media session, through caney's plug-in (`android/src/main/java/dev/boriken/caney/CaneyPlaying.java`) over the
/// `caney/playing` channel: `picture`, `show`, `state` and `clear` go there, a pressed key comes back by its name.
///
/// Other apps may read what a session shows, so an address, which may carry a ticket, is not given to it: bytes alone are.
final class AndroidPlaying {
  static const _channel = MethodChannel('caney/playing');

  // Of `android.media.session.PlaybackState`.
  static const _stateNone = 0, _statePaused = 2, _statePlaying = 3;
  static const _stop = 1, _pause = 2, _play = 4, _rewind = 8;
  static const _previous = 16, _next = 32, _forward = 64;
  static const _seek = 256, _playPause = 512;

  PlayingInfo? _info;
  PlayingKeys _keys = const PlayingKeys();
  List<Uint8List> _pictures = const [];
  bool _begun = false;

  int _state = _stateNone;
  Duration _at = Duration.zero;
  Duration? _length;
  double _rate = 1;
  Stopwatch _since = clock.stopwatch();

  void show(PlayingInfo info, PlayingKeys keys) {
    _info = info;
    _keys = keys;
    if (!_begun) {
      _begun = true;
      WidgetsFlutterBinding.ensureInitialized();
      _channel.setMethodCallHandler(_heard);
      // What a hot restart left there.
      _send('clear');
    }
    final pictures = _readable(info.pictures);
    if (!listEquals(pictures, _pictures)) {
      _pictures = pictures;
      _send('picture', pictures);
    }
    _words();
    _tell();
  }

  void position({
    required Duration at,
    required Duration? length,
    required double rate,
    required bool playing,
  }) {
    final known = length != null && length > Duration.zero ? length : null;
    _rate = rate.isFinite && rate != 0 ? rate : 1;
    _state = playing && rate != 0 ? _statePlaying : _statePaused;
    _at = known == null ? Duration.zero : _within(at, known);
    _since = clock.stopwatch()..start();
    final other = known != _length;
    _length = known;
    if (other) _words();
    _tell();
  }

  void clear() {
    final shown = _info != null;
    _info = null;
    _keys = const PlayingKeys();
    _pictures = const [];
    _state = _stateNone;
    _at = Duration.zero;
    _length = null;
    _rate = 1;
    if (shown) _send('clear');
  }

  /// The files of bytes, the largest first: the plug-in shows the first that this Android reads.
  static List<Uint8List> _readable(List<PlayingPicture> pictures) => [
    for (final PlayingPicture(:bytes, :type) in pictures)
      if (bytes != null && !type!.startsWith('image/svg')) bytes,
  ]..sort((a, b) => b.length.compareTo(a.length));

  static Duration _within(Duration at, Duration length) => at < Duration.zero
      ? Duration.zero
      : at > length
      ? length
      : at;

  void _words() {
    final info = _info;
    if (info == null) return;
    _send('show', {
      'title': info.title,
      'artist': info.artist,
      'collection': info.collection,
      'length': _length?.inMilliseconds ?? -1,
    });
  }

  void _tell() {
    // A player's last word after `clear` would make a session anew, with nothing in it.
    if (_info == null) return;
    final length = _length;
    // Where it is by now: the system counts on from the moment it is told.
    final now = _state == _statePlaying ? _at + _since.elapsed * _rate : _at;
    final keys = _keys;
    _send('state', {
      'state': _state,
      'at': length == null ? -1 : _within(now, length).inMilliseconds,
      'rate': _rate,
      'actions':
          (keys.play == null ? 0 : _play) |
          (keys.pause == null ? 0 : _pause) |
          (keys.play == null || keys.pause == null ? 0 : _playPause) |
          (keys.stop == null ? 0 : _stop) |
          (keys.next == null ? 0 : _next) |
          (keys.previous == null ? 0 : _previous) |
          (keys.skip == null ? 0 : _rewind | _forward) |
          (keys.seek == null ? 0 : _seek),
    });
  }

  Future<void> _heard(MethodCall call) async {
    final keys = _keys;
    switch (call.method) {
      case 'play':
        keys.play?.call();
      case 'pause':
        keys.pause?.call();
      case 'stop':
        keys.stop?.call();
      case 'next':
        keys.next?.call();
      case 'previous':
        keys.previous?.call();
      case 'back':
        keys.skip?.call(-keys.skipBack);
      case 'forward':
        keys.skip?.call(keys.skipForward);
      case 'seek':
        keys.seek?.call(Duration(milliseconds: call.arguments as int));
    }
  }

  void _send(String method, [Object? arguments]) =>
      unawaited(_quietly(method, arguments));

  static Future<void> _quietly(String method, Object? arguments) async {
    try {
      await _channel.invokeMethod<void>(method, arguments);
    } on Object {
      // An app built without the plug-in, or a system that takes no session: nothing is shown.
    }
  }
}
