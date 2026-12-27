part of 'instance_link.dart';

// A hand-over is a stream of its own: the sender sends the id, the kind and what, in that order; the receiver answers ready, the
// sender go, the receiver have, each one byte. A refusal is the stream closed as refused, with the reason as its text.
const _handOverProtocol = 'caney/hand-over';

// The fate of an id, asked on a later link: the sender sends the id, the receiver answers one byte, a [HandOverFate]'s index.
const _fateProtocol = 'caney/fate';

const _ready = 1;
const _go = 1;
const _have = 2;

/// The most bytes of UTF-8 a hand-over's id or kind may have.
const int _maxWord = 256;

/// What a hand-over came to, for its sender.
sealed class HandOverResult {
  const HandOverResult();
}

/// The other end has it and runs it: let it go.
final class HandOverTaken extends HandOverResult {
  const HandOverTaken();
}

/// The other end did not take it: refused, nobody there takes hand-overs, or its start failed. Keep it.
final class HandOverRefused extends HandOverResult {
  const HandOverRefused(this.why);

  /// Words to show the person, as the other end gave them; at most 256 bytes.
  final String why;
}

/// The timeout passed before the other end was ready, and the offer was withdrawn. Keep it.
final class HandOverWithdrawn extends HandOverResult {
  const HandOverWithdrawn();
}

/// The link ended before an answer: the other end may have it. Keep it, and ask [InstanceLink.fateOf] on the next link.
final class HandOverUnknown extends HandOverResult {
  const HandOverUnknown();
}

/// What the other end remembers of a hand-over's id.
enum HandOverFate {
  /// It has it.
  taken,

  /// It did not take it.
  notTaken,

  /// It does not remember: its page loaded again, or the id is older than its last 256.
  forgotten,
}

/// What an instance remembers of the hand-overs offered to it, by its own id, for this run of the program.
final class _Memory {
  _Memory._();

  static final _all = <String, _Memory>{};

  /// The memory of the instance whose id is [me].
  static _Memory of(String me) => _all.putIfAbsent(me, _Memory._);

  /// How many settled ids are kept.
  static const kept = 256;

  // In the order they settled, oldest first.
  final _settled = <String, bool>{};
  final _open = <String, Future<bool>>{};

  /// Whether [id] was taken, or null when it is not remembered.
  bool? settled(String id) => _settled[id];

  /// What an offer of [id] that is open comes to, or null when none is open.
  Future<bool>? open(String id) => _open[id];

  /// Remembers [id] as open until [outcome], whether it was taken.
  void opened(String id, Future<bool> outcome) {
    _open[id] = outcome;
    // Registered before anyone else waits for it, so a waiter finds the id settled.
    unawaited(
      outcome.then((taken) {
        _open.remove(id);
        _settled.remove(id);
        _settled[id] = taken;
        while (_settled.length > kept) {
          _settled.remove(_settled.keys.first);
        }
      }),
    );
  }
}

/// A hand-over the other end offers. What arrives is data: the app takes it by its own rule or the person's, never caney.
final class HandOverOffer {
  HandOverOffer._(
    this._stream, {
    required this.id,
    required this.kind,
    required this.what,
    required this.from,
  }) {
    // The sender sends nothing before ready, so what comes first is the withdrawal, the end of the link, or go.
    _next = _stream.receive().then<Uint8List?>(
      (message) => message,
      onError: (Object _) => null,
    );
    unawaited(
      _next.then((_) {
        if (_answered) return;
        _answered = true;
        _stream.close();
        _settle(false);
      }),
    );
  }

  final MuxStream _stream;
  late final Future<Uint8List?> _next;
  final _outcome = Completer<bool>();
  var _answered = false;

  /// The sender's id for it, the same each time it is offered.
  final String id;

  /// What it is, in the app's words.
  final String kind;

  /// What it holds: an id and a little state, at most [InstanceLink.maxHandOver] bytes.
  final Uint8List what;

  /// What the sender says of itself.
  final InstanceInfo from;

  /// What it comes to: true as soon as it was taken for good, false once it was refused or withdrawn, or the link ended before.
  Future<bool> get outcome => _outcome.future;

  /// Takes it, once the app is ready to: says so, waits for the sender's go, runs [start], and tells the sender it has it.
  ///
  /// Answers true once [start] has completed. False, and [start] not run, when the offer was withdrawn, refused, or the link
  /// ended before the go came. A [start] that throws is a refusal to the sender, which keeps it, and its error is thrown here.
  Future<bool> take(Future<void> Function() start) async {
    if (_answered) return false;
    _answered = true;
    try {
      await _stream.send(Uint8List.fromList([_ready]));
    } on StreamEnded {
      return _settle(false);
    }
    final go = await _next;
    if (go == null || go.length != 1 || go[0] != _go) {
      _stream.close();
      return _settle(false);
    }
    try {
      await start();
    } on Object {
      _stream.close(CloseReason.refused, 'It could not be opened here.');
      _settle(false);
      rethrow;
    }
    _settle(true);
    try {
      await _stream.send(Uint8List.fromList([_have]));
      await _stream.finish();
    } on StreamEnded {
      // The link ended after the go: the sender asks its fate on the next one.
    }
    _stream.close();
    return true;
  }

  /// Refuses it, with [why] to show the person at the other end. Does nothing once it was taken or settled.
  void refuse([String why = 'Not taken.']) {
    if (_answered) return;
    _answered = true;
    _stream.close(CloseReason.refused, why);
    _settle(false);
  }

  bool _settle(bool taken) {
    if (!_outcome.isCompleted) _outcome.complete(taken);
    return taken;
  }
}

/// Offers [id] over the stream [turn] will open, and answers what it came to.
///
/// The [timeout] runs from here to the other end's ready, so a stream that waits for its turn or a channel that does not take
/// the messages is withdrawn at its time like any other.
Future<HandOverResult> _sendHandOver(
  _OpenTurn turn, {
  required Uint8List id,
  required Uint8List kind,
  required Uint8List what,
  required Duration timeout,
}) async {
  final result = Completer<HandOverResult>();
  var going = false;
  MuxStream? stream;
  final timer = Timer(timeout, () {
    if (going || result.isCompleted) return;
    result.complete(const HandOverWithdrawn());
    turn.cancelled = true;
    stream?.close();
  });
  unawaited(() async {
    try {
      final opened = stream = await turn.stream.future;
      if (result.isCompleted) {
        opened.close();
        return;
      }
      await opened.send(id);
      await opened.send(kind);
      await opened.send(what);
      for (;;) {
        final message = await opened.receive();
        if (result.isCompleted) return;
        if (message == null) {
          result.complete(const HandOverRefused(''));
          return;
        }
        if (message.length != 1) continue;
        if (message[0] == _have) {
          result.complete(const HandOverTaken());
          return;
        }
        if (message[0] == _ready && !going) {
          // From here on the sender withdraws no more, however long the start takes.
          going = true;
          timer.cancel();
          await opened.send(Uint8List.fromList([_go]));
        }
      }
    } on StreamEnded catch (end) {
      if (result.isCompleted) return;
      result.complete(
        end.reason == 'refused'
            ? HandOverRefused(end.text)
            : const HandOverUnknown(),
      );
    }
  }());
  final answer = await result.future;
  timer.cancel();
  stream?.close();
  return answer;
}

/// Serves a hand-over stream the other end opened: checks it, answers an id already taken, waits for one still open, and
/// gives the rest to [offer], which is null when nobody listens.
Future<void> _receiveHandOver(
  MuxStream stream, {
  required _Memory memory,
  required InstanceInfo from,
  required int maxWhat,
  required void Function(HandOverOffer offer)? Function() offer,
}) async {
  try {
    final id = await stream.receive();
    final kind = await stream.receive();
    final what = await stream.receive();
    if (id == null || kind == null || what == null) {
      stream.close();
      return;
    }
    if (id.length > _maxWord ||
        kind.length > _maxWord ||
        what.length > maxWhat) {
      stream.close(CloseReason.refused, 'The hand-over is too large.');
      return;
    }
    final idText = utf8.decode(id);
    final kindText = utf8.decode(kind);
    for (;;) {
      final open = memory.open(idText);
      if (open == null) break;
      if (await open) break;
    }
    if (memory.settled(idText) ?? false) {
      await stream.send(Uint8List.fromList([_have]));
      await stream.finish();
      stream.close();
      return;
    }
    final give = offer();
    if (give == null) {
      stream.close(CloseReason.refused, 'Nothing here takes it.');
      return;
    }
    final made = HandOverOffer._(
      stream,
      id: idText,
      kind: kindText,
      what: what,
      from: from,
    );
    memory.opened(idText, made._outcome.future);
    give(made);
  } on FormatException {
    stream.close(CloseReason.refused, 'The hand-over is not text.');
  } on StreamEnded {
    stream.close();
  }
}

/// Asks over a new fate stream of [open] what became of [id].
Future<HandOverFate> _askFate(
  Future<MuxStream> Function() open,
  Uint8List id,
) async {
  final stream = await open();
  try {
    await stream.send(id);
    final answer = await stream.receive();
    if (answer == null ||
        answer.length != 1 ||
        answer[0] >= HandOverFate.values.length) {
      throw const StreamEnded('broken', 'the answer is no fate');
    }
    return HandOverFate.values[answer[0]];
  } finally {
    stream.close();
  }
}

/// Answers a fate stream the other end opened, once any offer of the id that is open has settled.
Future<void> _answerFate(MuxStream stream, _Memory memory) async {
  try {
    final id = await stream.receive();
    if (id == null || id.length > _maxWord) {
      stream.close(CloseReason.refused);
      return;
    }
    final text = utf8.decode(id, allowMalformed: true);
    final open = memory.open(text);
    if (open != null) await open;
    final fate = switch (memory.settled(text)) {
      true => HandOverFate.taken,
      false => HandOverFate.notTaken,
      null => HandOverFate.forgotten,
    };
    await stream.send(Uint8List.fromList([fate.index]));
    await stream.finish();
  } on StreamEnded {
    // The asker or the link went first.
  } finally {
    stream.close();
  }
}
