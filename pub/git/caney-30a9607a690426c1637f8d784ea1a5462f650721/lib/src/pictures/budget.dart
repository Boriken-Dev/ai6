import 'dart:async';
import 'dart:collection';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';

/// The pixels being decoded at once. A picture of more than these decodes alone.
const _atOnce = 32 * 1000 * 1000;

var _decodes = _Turns();

/// Forgets the decodes on their way, between tests.
@visibleForTesting
void forgetPictureDecodes() => _decodes = _Turns();

final class _Turns {
  var _held = 0;
  final _waiting = Queue<(int, Completer<void>)>();

  bool _fits(int pixels) => _held == 0 || _held + pixels <= _atOnce;

  /// Runs [work] when [pixels] fit beside what runs, in the order asked.
  Future<T> run<T>(int pixels, Future<T> Function() work) async {
    if (_waiting.isEmpty && _fits(pixels)) {
      _held += pixels;
    } else {
      final turn = Completer<void>();
      _waiting.add((pixels, turn));
      await turn.future;
    }
    try {
      return await work();
    } finally {
      _held -= pixels;
      while (_waiting.isNotEmpty && _fits(_waiting.first.$1)) {
        final (next, turn) = _waiting.removeFirst();
        _held += next;
        turn.complete();
      }
    }
  }
}

/// Runs [work], which decodes [pixels], in its turn.
Future<T> inDecodeTurn<T>(int pixels, Future<T> Function() work) =>
    _decodes.run(pixels, work);

/// A codec whose frames of [pixels] are decoded in their turn. An engine decodes at [ui.Codec.getNextFrame].
final class TurnCodec implements ui.Codec {
  TurnCodec(this._codec, this.pixels);

  final ui.Codec _codec;
  final int pixels;
  final _gone = Completer<ui.FrameInfo?>();

  @override
  int get frameCount => _codec.frameCount;

  @override
  int get repetitionCount => _codec.repetitionCount;

  @override
  Future<ui.FrameInfo> getNextFrame() async {
    final frame = await inDecodeTurn<ui.FrameInfo?>(pixels, () async {
      if (_gone.isCompleted) return null;
      final next = _codec.getNextFrame();
      // One that comes after all is nobody's.
      unawaited(
        next.then((frame) {
          if (_gone.isCompleted) frame.image.dispose();
        }, onError: (Object _) {}),
      );
      // An engine may never answer for a codec disposed of: the turn comes back then all the same.
      return Future.any<ui.FrameInfo?>([next, _gone.future]);
    });
    // Whoever disposed of it is not waiting any more.
    return frame ?? await Completer<ui.FrameInfo>().future;
  }

  @override
  void dispose() {
    if (!_gone.isCompleted) _gone.complete();
    _codec.dispose();
  }
}
