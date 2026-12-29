import 'dart:async';
import 'dart:typed_data';

import 'package:cabuya/cabuya.dart';
import 'package:flutter_test/flutter_test.dart';

import 'older_link/cabuya_dd94f6e4.dart' as older;

/// A stream, whichever copy of the library holds it.
typedef _Stream = ({
  Uint8List metadata,
  Future<void> Function(Uint8List message) send,
  Future<void> Function() finish,
  Future<Uint8List?> Function() receive,
  void Function(String why) refuse,
  void Function() close,
});

/// One end of a link in memory.
typedef _End = ({
  Future<_Stream> Function(String protocol, Uint8List metadata) open,
  Future<_Stream?> Function() accept,
  String? Function() ended,
  Future<void> Function() close,
});

typedef _Way = StreamController<Uint8List>;

/// More than a stream's window, so it needs the reader's credit as well as many frames.
const _long = 3 * 1024 * 1024;

/// The copy the app is built with.
_End _current(_Way from, _Way to, Side side) {
  final mux = Mux(
    incoming: from.stream,
    send: (bytes) async => to.add(bytes),
    side: side,
    limits: const MuxLimits(maxMessage: _long),
  );
  _Stream of(MuxStream stream) => (
    metadata: stream.metadata,
    send: stream.send,
    finish: stream.finish,
    receive: stream.receive,
    refuse: (why) => stream.close(CloseReason.refused, why),
    close: stream.close,
  );
  return (
    open: (protocol, metadata) async => of(await mux.open(protocol, metadata)),
    accept: () async => switch (await mux.accept()) {
      final stream? => of(stream),
      null => null,
    },
    ended: () => mux.ended,
    close: mux.close,
  );
}

/// The copy a tab, an app or a gateway from before the update runs.
_End _older(_Way from, _Way to, older.Side side) {
  final mux = older.Mux(
    incoming: from.stream,
    send: (bytes) async => to.add(bytes),
    side: side,
    limits: const older.MuxLimits(maxMessage: _long),
  );
  _Stream of(older.MuxStream stream) => (
    metadata: stream.metadata,
    send: stream.send,
    finish: stream.finish,
    receive: stream.receive,
    refuse: (why) => stream.close(older.CloseReason.refused, why),
    close: stream.close,
  );
  return (
    open: (protocol, metadata) async => of(await mux.open(protocol, metadata)),
    accept: () async => switch (await mux.accept()) {
      final stream? => of(stream),
      null => null,
    },
    ended: () => mux.ended,
    close: mux.close,
  );
}

/// What the app and a gateway do on a link, each way: messages of any length to a stream opened with
/// metadata and back, a stream finished in order, and one refused.
Future<void> _useLink(_End dialed, _End answered) async {
  final long = Uint8List.fromList([
    for (var i = 0; i < _long; i++) (i * 31 + i ~/ 977) & 0xff,
  ]);
  for (final (opener, other) in [(dialed, answered), (answered, dialed)]) {
    final asked = await opener.open('diptel/1', Uint8List.fromList([1, 2, 3]));
    final served = (await other.accept())!;
    expect(served.metadata, [1, 2, 3]);
    for (final message in [
      Uint8List.fromList([7]),
      long,
      Uint8List.fromList([8, 9]),
    ]) {
      final sent = asked.send(message);
      final got = (await served.receive())!;
      await sent;
      final answered = served.send(got);
      expect(await asked.receive(), message);
      await answered;
    }
    await asked.finish();
    expect(await served.receive(), isNull);
    served.close();
    expect(await asked.receive(), isNull);
    asked.close();

    final unwanted = await opener.open('other/1', Uint8List(0));
    (await other.accept())!.refuse('nobody serves it');
    await expectLater(
      unwanted.receive(),
      throwsA(
        predicate((e) => '$e' == 'the stream ended: refused: nobody serves it'),
      ),
    );
  }
  expect(dialed.ended(), isNull);
  expect(answered.ended(), isNull);
  await dialed.close();
  await answered.close();
}

void main() {
  const timeout = Timeout(Duration(seconds: 60));

  test('the app works on a link to an older gateway', () async {
    final up = _Way();
    final down = _Way();
    await _useLink(
      _current(down, up, Side.dialed),
      _older(up, down, older.Side.answered),
    );
  }, timeout: timeout);

  test('an older app works on a link to a new gateway', () async {
    final up = _Way();
    final down = _Way();
    await _useLink(
      _older(down, up, older.Side.dialed),
      _current(up, down, Side.answered),
    );
  }, timeout: timeout);

  test('the older copy ends its link on a frame it does not know', () async {
    final up = _Way();
    final down = _Way();
    final end = _older(up, down, older.Side.answered);
    up.add(Uint8List.fromList([8, 0, 0, 0, 0]));
    expect(await end.accept(), isNull);
    expect(end.ended(), isNotNull);
  }, timeout: timeout);
}
