import 'dart:async';
import 'dart:typed_data';

import 'package:cabuya/cabuya.dart';

import 'channel.dart';

/// The window of each stream inside a [streamChannel]; the outer stream's must be larger.
const int innerWindow = 256 * 1024;

/// A channel over [stream], one stream of a cabuya link that exists (or one a gateway joined to another): the whole link goes
/// through it, so who may reach whom was decided when it opened.
///
/// It reads [stream] all the time, so a slow reader inside holds only its own stream's credit; each stream inside has a window of
/// 256 KB. Throws [ArgumentError] when [stream]'s own window is not larger than that.
LinkChannel streamChannel(MuxStream stream) {
  if (stream.window <= innerWindow) {
    throw ArgumentError.value(
      stream.window,
      'stream',
      'its window must be larger than $innerWindow bytes',
    );
  }
  return _StreamChannel(stream);
}

final class _StreamChannel implements LinkChannel, ChannelTerms {
  _StreamChannel(this._stream) {
    unawaited(_read());
  }

  final MuxStream _stream;
  final _incoming = StreamController<Uint8List>();

  @override
  MuxLimits get limits => const MuxLimits(
    window: innerWindow,
    maxWindow: innerWindow,
    maxFrame: 16 * 1024,
  );

  @override
  void begin({required bool first}) {}

  @override
  Stream<Uint8List> get incoming => _incoming.stream;

  // Into an unbounded queue, so the outer stream's credit always goes back; the inner streams' credit bounds what waits.
  Future<void> _read() async {
    try {
      for (;;) {
        final message = await _stream.receive();
        if (message == null) break;
        _incoming.add(message);
      }
    } on StreamEnded catch (error) {
      _incoming.addError(error);
    }
    _stream.close();
    await _incoming.close();
  }

  @override
  Future<void> send(Uint8List bytes) => _stream.send(bytes);

  @override
  Future<void> close() async => _stream.close();
}
