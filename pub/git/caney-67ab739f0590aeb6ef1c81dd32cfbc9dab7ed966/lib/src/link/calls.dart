import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:cabuya/cabuya.dart';
import 'package:flutter/foundation.dart'
    show ErrorDescription, FlutterError, FlutterErrorDetails, immutable;

import 'instance_link.dart';

// Calls and followed state over an InstanceLink, each over one of its streams. The request, the reply, the state and its updates
// are the app's own bytes, through its codec.

/// A failure a call's handler chose, which the caller sees as it was made.
@immutable
final class CallFailure implements Exception {
  const CallFailure(this.code, this.message);

  /// What the handler's author means by it; the call does not read it.
  final int code;
  final String message;

  @override
  String toString() => 'CallFailure($code): $message';
}

const int _ok = 0;
const int _failed = 1;

/// One call per stream: the caller opens a stream, sends the request, reads the reply and finishes; the other end serves it.
///
/// The request and the reply are the app's own bytes, through its codec; a request must not encode to nothing, which a stream
/// refuses. The reply carries one byte before it saying whether it is one or a [CallFailure].
abstract final class CallStream {
  /// Calls [protocol] over [link] and returns the reply.
  ///
  /// Throws [CallFailure] when the handler failed, and [StreamEnded] when no reply came: `link-lost` when the link went, the
  /// reason the other end gave when it closed the stream, `broken` when what came is no reply.
  static Future<R> call<Q, R>(
    InstanceLink link,
    String protocol,
    Q request, {
    required Uint8List Function(Q) encode,
    required R Function(Uint8List) decode,
    Uint8List? metadata,
  }) async {
    final stream = await link.open(protocol, metadata);
    try {
      await stream.send(encode(request));
      final reply = await stream.receive();
      if (reply == null) {
        throw const StreamEnded('done', 'the call ended without a reply');
      }
      try {
        await stream.finish();
      } on StreamEnded {
        // The reply came; a link that went since has nothing to be told.
      }
      final body = Uint8List.sublistView(reply, 1);
      if (reply[0] == _ok) return decode(body);
      if (reply[0] != _failed || body.length < 4) {
        throw const StreamEnded('broken', 'the reply is not one');
      }
      throw CallFailure(
        ByteData.sublistView(body).getInt32(0, Endian.little),
        utf8.decode(Uint8List.sublistView(body, 4), allowMalformed: true),
      );
    } finally {
      stream.close();
    }
  }

  /// Serves the call [stream] holds: reads the request, answers with what [handler] returns or the [CallFailure] it throws, and
  /// finishes.
  ///
  /// Any other error, of [handler] or a codec, is answered as a [CallFailure] with code 500 and no detail, and told here to
  /// [onError], or to [FlutterError.reportError] when there is none. So is a reply too large for the link to carry.
  static Future<void> serve<Q, R>(
    MuxStream stream, {
    required Q Function(Uint8List) decode,
    required Uint8List Function(R) encode,
    required FutureOr<R> Function(Q) handler,
    void Function(Object error, StackTrace stack)? onError,
  }) async {
    void report(Object error, StackTrace stack) {
      if (onError != null) {
        onError(error, stack);
      } else {
        FlutterError.reportError(
          FlutterErrorDetails(
            exception: error,
            stack: stack,
            library: 'caney',
            context: ErrorDescription(
              'while answering a call of ${stream.protocol}',
            ),
          ),
        );
      }
    }

    try {
      final request = await stream.receive();
      if (request == null) return;
      Uint8List reply;
      try {
        reply = Uint8List.fromList([
          _ok,
          ...encode(await handler(decode(request))),
        ]);
      } on CallFailure catch (failure) {
        reply = _failure(failure);
      } on Object catch (error, stack) {
        report(error, stack);
        reply = _failure(const CallFailure(500, 'The call failed'));
      }
      try {
        await stream.send(reply);
      } on ArgumentError catch (error, stack) {
        // Past the largest message the link carries: the caller is told, not left waiting.
        report(error, stack);
        await stream.send(_failure(const CallFailure(500, 'The call failed')));
      }
      await stream.finish();
    } on StreamEnded {
      // The caller or the link went first: there is no one to answer.
    } finally {
      stream.close();
    }
  }

  static Uint8List _failure(CallFailure failure) {
    final text = utf8.encode(failure.message);
    final out = Uint8List(5 + text.length);
    out[0] = _failed;
    ByteData.sublistView(out).setInt32(1, failure.code, Endian.little);
    out.setRange(5, out.length, text);
    return out;
  }
}

/// The app's functions between its state and updates and bytes, for [StatePublisher] and [StateStream].
@immutable
final class StateCodec<S, U> {
  const StateCodec({
    required this.encodeSnapshot,
    required this.decodeSnapshot,
    required this.encodeUpdate,
    required this.decodeUpdate,
  });

  final Uint8List Function(S) encodeSnapshot;
  final S Function(Uint8List) decodeSnapshot;
  final Uint8List Function(U) encodeUpdate;
  final U Function(Uint8List) decodeUpdate;
}

/// What a [StateStream] reads: a whole state, or one numbered update to it.
sealed class StateEvent<S, U> {
  const StateEvent();
}

final class StateSnapshot<S, U> extends StateEvent<S, U> {
  const StateSnapshot(this.state);
  final S state;
}

final class StateUpdate<S, U> extends StateEvent<S, U> {
  const StateUpdate(this.update);
  final U update;
}

const int _snapshotTag = 0;
const int _updateTag = 1;
const int _askTag = 2;
const int _numbered = 5;

Uint8List _numberedMessage(int tag, int number, Uint8List body) {
  final out = Uint8List(_numbered + body.length);
  out[0] = tag;
  ByteData.sublistView(out).setUint32(1, number, Endian.little);
  out.setRange(_numbered, out.length, body);
  return out;
}

/// The end of a state stream that owns the state: it sends a snapshot, then each update with the next number, and a new snapshot
/// whenever the follower asks for one. Numbers are 32 bits and do not wrap.
///
/// A follower that reads slowly holds the stream. Past [maxPending] updates waiting, they are dropped and one snapshot goes in
/// their place.
final class StatePublisher<S, U> {
  /// Starts publishing on [stream].
  StatePublisher(
    this.stream,
    this.codec, {
    required this.snapshot,
    this.maxPending = 256,
  }) : assert(maxPending > 0) {
    _queueSnapshot();
    unawaited(_listen());
  }

  final MuxStream stream;
  final StateCodec<S, U> codec;

  /// Reads the state as it is when a snapshot is sent.
  final S Function() snapshot;

  /// The most updates that wait to be sent.
  final int maxPending;
  var _number = 0;
  Future<void> _tail = Future.value();

  // The updates waiting, by number, and the snapshot that is to go in place of those dropped.
  final _waiting = <int, Uint8List>{};
  Future<void>? _catchUp;
  var _snapshotWaiting = false;

  /// Sends [update] as the next number. Call it right after the state changed, with no wait between: a snapshot sent meanwhile
  /// carries the number of the last update made before it. Completes when it was sent, or dropped for a snapshot.
  Future<void> update(U update) {
    final number = ++_number;
    // The snapshot to come is read when it is sent, so it carries this one too.
    final catchUp = _catchUp;
    if (catchUp != null) return catchUp;
    if (_waiting.length >= maxPending) {
      _waiting.clear();
      return _catchUp = _enqueue(() {
        _catchUp = null;
        return _sendSnapshot();
      });
    }
    _waiting[number] = codec.encodeUpdate(update);
    return _enqueue(() async {
      final body = _waiting.remove(number);
      if (body == null) return;
      await stream.send(_numberedMessage(_updateTag, number, body));
    });
  }

  /// Says there is nothing more and lets the stream go.
  Future<void> close() async {
    try {
      await _enqueue(stream.finish);
    } finally {
      stream.close();
    }
  }

  // A snapshot already waiting is read when it is sent, so it answers every ask made before: a follower that asks again and again
  // gets one more, not one for each.
  void _queueSnapshot() {
    if (_snapshotWaiting) return;
    _snapshotWaiting = true;
    unawaited(
      _enqueue(() {
        _snapshotWaiting = false;
        return _sendSnapshot();
      }).then<void>((_) {}, onError: (Object _) {}),
    );
  }

  Future<void> _sendSnapshot() => stream.send(
    _numberedMessage(_snapshotTag, _number, codec.encodeSnapshot(snapshot())),
  );

  Future<void> _enqueue(Future<void> Function() job) {
    final result = _tail.then((_) => job());
    _tail = result.then<void>((_) {}, onError: (Object _) {});
    return result;
  }

  Future<void> _listen() async {
    try {
      for (;;) {
        final message = await stream.receive();
        if (message == null) return;
        if (message[0] == _askTag) _queueSnapshot();
      }
    } on StreamEnded {
      // The follower or the link went; the next update says so.
    }
  }
}

/// The end of a state stream that follows: [events] is the snapshot, then the updates in order. An update that skips a number is
/// not given; a new snapshot is asked for, and the updates after the gap are dropped until it comes.
final class StateStream<S, U> {
  StateStream(this.stream, this.codec);

  final MuxStream stream;
  final StateCodec<S, U> codec;

  /// The events, read from the stream when listened to, and read no faster than they are taken. Ends when the publisher closed in
  /// order; fails with [StreamEnded] when the stream or the link ended otherwise. The stream is closed when the events end, in order or not, and when the subscription is cancelled.
  late final Stream<StateEvent<S, U>> events = _open();

  Stream<StateEvent<S, U>> _open() {
    late StreamController<StateEvent<S, U>> out;
    Completer<void>? resumed;
    out = StreamController<StateEvent<S, U>>(
      onListen: () => unawaited(_pump(out, () => resumed?.future)),
      onPause: () => resumed ??= Completer<void>(),
      onResume: () {
        resumed?.complete();
        resumed = null;
      },
      onCancel: stream.close,
    );
    return out.stream;
  }

  Future<void> _pump(
    StreamController<StateEvent<S, U>> out,
    Future<void>? Function() paused,
  ) async {
    int? last;
    var asked = false;
    try {
      while (!out.isClosed) {
        await paused();
        final message = await stream.receive();
        if (message == null || out.isClosed) break;
        if (message.length < _numbered) continue;
        final number = ByteData.sublistView(message)
            .getUint32(1, Endian.little);
        final body = Uint8List.sublistView(message, _numbered);
        switch (message[0]) {
          case _snapshotTag:
            last = number;
            asked = false;
            out.add(StateSnapshot<S, U>(codec.decodeSnapshot(body)));
          case _updateTag:
            if (last != null && number <= last) continue;
            if (last != null && number == last + 1) {
              last = number;
              out.add(StateUpdate<S, U>(codec.decodeUpdate(body)));
            } else if (!asked) {
              asked = true;
              await stream.send(Uint8List.fromList([_askTag]));
            }
        }
      }
    } on Object catch (error) {
      if (!out.isClosed) out.addError(error);
    }
    // Whatever ended the events, the stream goes with them, listener or not.
    stream.close();
    if (!out.isClosed) unawaited(out.close());
  }
}
