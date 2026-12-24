import 'dart:async';
import 'dart:typed_data';

import 'package:cabuya/cabuya.dart';

/// A two-way channel of whole messages between two instances of an app, which an [InstanceLink] runs over.
///
/// It was admitted before it is given: nothing over it proves who the other end is.
abstract interface class LinkChannel {
  /// The messages from the other end, in order. Done when the channel ended, from either side; an error, then done, when it
  /// failed. A message that comes before a listener waits for one.
  Stream<Uint8List> get incoming;

  /// Sends one message, of one byte or more. Throws [StreamEnded] once the channel has ended.
  Future<void> send(Uint8List bytes);

  /// Ends the channel at both ends.
  Future<void> close();
}

/// What a channel asks of the link over it, for the channels caney makes; one the app makes gets cabuya's defaults.
abstract interface class ChannelTerms {
  /// The limits of the multiplexer over the channel, the same at both ends.
  MuxLimits get limits;

  /// Called by `InstanceLink.connect` before anything is sent, with whether this end made the channel's name.
  void begin({required bool first});
}

/// Two ends of one channel in memory, for tests: what one sends the other receives, in a later microtask.
(LinkChannel, LinkChannel) memoryChannels() {
  final toA = StreamController<Uint8List>();
  final toB = StreamController<Uint8List>();
  final shared = _MemoryState(toA, toB);
  return (_MemoryEnd(shared, toA, toB), _MemoryEnd(shared, toB, toA));
}

final class _MemoryState {
  _MemoryState(this.a, this.b);
  final StreamController<Uint8List> a;
  final StreamController<Uint8List> b;
  var ended = false;

  Future<void> end() async {
    if (ended) return;
    ended = true;
    unawaited(a.close());
    unawaited(b.close());
  }
}

final class _MemoryEnd implements LinkChannel {
  _MemoryEnd(this._state, this._in, this._out);

  final _MemoryState _state;
  final StreamController<Uint8List> _in;
  final StreamController<Uint8List> _out;

  @override
  Stream<Uint8List> get incoming => _in.stream;

  @override
  Future<void> send(Uint8List bytes) async {
    if (_state.ended) throw const StreamEnded('link-lost');
    _out.add(Uint8List.fromList(bytes));
  }

  @override
  Future<void> close() => _state.end();
}
