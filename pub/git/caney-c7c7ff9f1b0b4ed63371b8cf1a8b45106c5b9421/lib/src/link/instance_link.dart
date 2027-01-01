import 'dart:async';
import 'dart:collection';
import 'dart:convert';
import 'dart:typed_data';

import 'package:cabuya/cabuya.dart';
import 'package:flutter/foundation.dart' show immutable;

import 'channel.dart';

part 'hand_over.dart';

// caney's own streams on a link. The app's protocols may not begin with `caney/`.
const _ownPrefix = 'caney/';
const _helloProtocol = 'caney/hello';

/// The most bytes of UTF-8 an [InstanceInfo]'s id or name may have.
const int _maxInfo = 256;

/// What an instance says of itself: something to show the person, never a permission.
@immutable
final class InstanceInfo {
  /// [id] is one byte to 256 bytes of UTF-8; [name] at most 256.
  const InstanceInfo({required this.id, required this.name});

  final String id;
  final String name;

  @override
  bool operator ==(Object other) =>
      other is InstanceInfo && other.id == id && other.name == name;

  @override
  int get hashCode => Object.hash(id, name);

  @override
  String toString() => 'InstanceInfo($id, $name)';
}

/// Which end of a channel this is: [first] made the channel's name or opened the stream, [second] is the other.
enum LinkSide { first, second }

/// A link between two running instances of an app, over a [LinkChannel]: named streams of cabuya's multiplexer, which owns the
/// wire, and a hand-over.
///
/// An end that goes and comes back is a new link: nothing is replayed.
final class InstanceLink {
  InstanceLink._(this._channel, this._me, MuxLimits limits, Side side) {
    _mux = Mux(
      incoming: _feed.stream,
      send: _channel.send,
      side: side,
      limits: limits,
    );
    _listen = _channel.incoming.listen(
      _feed.add,
      onError: (Object error) {
        _channelError ??= error;
        _lose('failed');
      },
      onDone: () => _lose('ended'),
    );
    unawaited(_pump());
  }

  /// Links over [channel], telling the other end [me], and completes once the other end has said who it is.
  ///
  /// Throws [ArgumentError] when [me] is out of its bounds, [TimeoutException] when the other end said nothing within [timeout]
  /// (the channel is closed then), and [StreamEnded] when the channel ended first (with the reason the channel gave: `refused`
  /// for a page channel that has two ends already) or the other end said too much of itself (`broken`).
  static Future<InstanceLink> connect(
    LinkChannel channel, {
    required InstanceInfo me,
    required LinkSide side,
    Duration timeout = const Duration(seconds: 10),
  }) async {
    final id = utf8.encode(me.id);
    final name = utf8.encode(me.name);
    if (id.isEmpty || id.length > _maxInfo) {
      throw ArgumentError.value(me.id, 'me.id', 'one to $_maxInfo bytes');
    }
    if (name.length > _maxInfo) {
      throw ArgumentError.value(me.name, 'me.name', 'at most $_maxInfo bytes');
    }
    final terms = channel is ChannelTerms ? channel as ChannelTerms : null;
    terms?.begin(first: side == LinkSide.first);
    final link = InstanceLink._(
      channel,
      me,
      terms?.limits ?? const MuxLimits(),
      side == LinkSide.first ? Side.dialed : Side.answered,
    );
    unawaited(link._sayHello(id, name));
    try {
      link.peer = await link._heard.future.timeout(timeout);
    } on TimeoutException {
      await link.close();
      throw TimeoutException('the other end did not answer', timeout);
    }
    // In a later turn, once the caller has its link and listens to what it wants of it.
    Timer.run(() => link._introduce(true));
    return link;
  }

  final LinkChannel _channel;
  final InstanceInfo _me;
  late final _memory = _Memory.of(_me.id);
  final _offers = StreamController<HandOverOffer>.broadcast();
  final _sending = <String, Future<HandOverResult>>{};

  // Synchronous, so the multiplexer hears the end of the channel in the turn it happens.
  final _feed = StreamController<Uint8List>(sync: true);
  late final Mux _mux;
  late final StreamSubscription<Uint8List> _listen;
  Object? _channelError;
  final _heard = Completer<InstanceInfo>();

  // True once connect has given the link to the app; false when the link ended before.
  final _introduced = Completer<bool>();
  final _ended = Completer<String>();
  String? _why;
  final _waiting = Queue<MuxStream>();
  Completer<void> _arrived = Completer();

  /// What the other end says of itself.
  late final InstanceInfo peer;

  /// Opens a stream for [protocol], a token of printable ASCII with no spaces, commas or equals signs that does not begin with
  /// `caney/`. [metadata] reaches the end that accepts it.
  ///
  /// The multiplexer holds 16 streams of one protocol, and 32 in all, open at once. A stream asked for past that waits for its
  /// turn, in the order asked, until one closes or the link ends.
  ///
  /// Throws [ArgumentError] for a protocol of caney's or one that is no token, and [StreamEnded] when the link has ended.
  Future<MuxStream> open(String protocol, [Uint8List? metadata]) {
    if (protocol.startsWith(_ownPrefix)) {
      throw ArgumentError.value(protocol, 'protocol', 'caney/ is caney\'s own');
    }
    return _queueOpen(protocol, metadata).stream.future;
  }

  // Streams to open, by protocol, in the order asked. The multiplexer refuses one past its limits with a StateError, and says
  // nothing when a stream closes, so the head of a queue asks again until there is room.
  final _openQueues = <String, Queue<_OpenTurn>>{};

  _OpenTurn _queueOpen(String protocol, Uint8List? metadata) {
    final turn = _OpenTurn(protocol, metadata);
    final queue = _openQueues[protocol];
    if (queue != null) {
      queue.add(turn);
    } else {
      _openQueues[protocol] = Queue.of([turn]);
      unawaited(_openInTurns(protocol));
    }
    return turn;
  }

  Future<void> _openInTurns(String protocol) async {
    final queue = _openQueues[protocol]!;
    while (queue.isNotEmpty) {
      final turn = queue.first;
      if (turn.cancelled) {
        queue.removeFirst();
        continue;
      }
      try {
        final stream = await _mux.open(protocol, turn.metadata);
        queue.removeFirst();
        if (turn.cancelled) {
          stream.close();
        } else {
          turn.stream.complete(stream);
        }
      } on StateError {
        await Future<void>.delayed(const Duration(milliseconds: 20));
      } on Object catch (error) {
        queue.removeFirst();
        if (!turn.cancelled) turn.stream.completeError(error);
      }
    }
    _openQueues.remove(protocol);
  }

  /// The next stream the other end opened, or null when the link has ended. Never one of caney's own.
  Future<MuxStream?> accept() async {
    for (;;) {
      if (_waiting.isNotEmpty) return _waiting.removeFirst();
      if (_why != null) return null;
      await _arrived.future;
    }
  }

  /// Why the link ended: `closed` (this end closed it), `ended` (the other end closed it, or its channel ended), `failed` (the
  /// channel failed), `silent` (nothing came for the heartbeat's time), or `protocol` (the other end does not speak this).
  ///
  /// Every stream of the link ends then, and its reader sees [StreamEnded] with the reason `link-lost`.
  Future<String> get ended => _ended.future;

  /// Ends the link at both ends. Does nothing once it has ended.
  Future<void> close() async {
    _lose('closed');
    await _channel.close();
  }

  /// The most bytes of [handOver]'s `what`.
  static const maxHandOver = 64 * 1024;

  /// Offers the other end [what] to take over, as [id], a hand-over of its own (a random one), and answers what it came to.
  ///
  /// The other end gets ready and says so; if this end still waits it answers go, and only then the other end starts it and
  /// says it has it. [timeout] runs from the call until the other end is ready, waiting for its turn and sending included (16
  /// hand-overs may be open at once, the others wait in the order asked): then the offer is withdrawn. After the go this end waits as
  /// long as the start takes, or until the link ends. The same [id] offered again is the same hand-over: an id taken is answered
  /// [HandOverTaken] again, and a second call while one is under way on this link answers what the first does.
  ///
  /// Only for what a person looks at (a page, a draft), which twice is a nuisance and gone a loss. Not for what acts and of which
  /// there may be one only (a run, an account, a lock). Anything large goes in a stream of this link that [what] names.
  ///
  /// Throws [ArgumentError] when [id] or [kind] is not 1 to 256 bytes of UTF-8 or [what] not 1 to [maxHandOver] bytes.
  Future<HandOverResult> handOver(
    String id,
    String kind,
    Uint8List what, {
    Duration timeout = const Duration(seconds: 60),
  }) {
    final idBytes = _word(id, 'id');
    final kindBytes = _word(kind, 'kind');
    if (what.isEmpty || what.length > maxHandOver) {
      throw ArgumentError.value(
        what.length,
        'what',
        'one to $maxHandOver bytes',
      );
    }
    final under = _sending[id];
    if (under != null) return under;
    final result = _sendHandOver(
      _queueOpen(_handOverProtocol, null),
      id: idBytes,
      kind: kindBytes,
      what: Uint8List.fromList(what),
      timeout: timeout,
    );
    _sending[id] = result;
    unawaited(result.whenComplete(() => _sending.remove(id)));
    return result;
  }

  /// What the other end remembers of hand-over [id]: asked on a later link after [HandOverUnknown]. An offer of it still open
  /// there, or a start still running, is waited for.
  ///
  /// Throws [ArgumentError] for an id out of its bounds and [StreamEnded] when the link ended first.
  Future<HandOverFate> fateOf(String id) => _askFate(
    () => _queueOpen(_fateProtocol, null).stream.future,
    _word(id, 'id'),
  );

  /// The hand-overs the other end offers. While nobody listens every offer is refused: listen as soon as [connect] has answered,
  /// before anything else is awaited, and one the other end offered at once is not missed. Done when the link ended.
  Stream<HandOverOffer> get offers => _offers.stream;

  static Uint8List _word(String text, String name) {
    final bytes = utf8.encode(text);
    if (bytes.isEmpty || bytes.length > _maxWord) {
      throw ArgumentError.value(text, name, 'one to $_maxWord bytes');
    }
    return bytes;
  }

  Future<void> _sayHello(Uint8List id, Uint8List name) async {
    try {
      final stream = await _mux.open(_helloProtocol, name);
      await stream.send(id);
      await stream.finish();
      stream.close();
    } on Object {
      // The link ended first; connect hears it from the link.
    }
  }

  Future<void> _pump() async {
    for (;;) {
      final stream = await _mux.accept();
      if (stream == null) break;
      if (!stream.protocol.startsWith(_ownPrefix)) {
        _waiting.add(stream);
        _wake();
      } else if (stream.protocol == _helloProtocol && !_heard.isCompleted) {
        unawaited(_hear(stream));
      } else {
        unawaited(_serveOwn(stream));
      }
    }
    _lose(_mux.ended == 'protocol' ? 'protocol' : 'silent');
  }

  // One of caney's own streams other than the hello; one it does not know is refused. The other end may send it together with its
  // hello, before the app here has its link.
  Future<void> _serveOwn(MuxStream stream) async {
    if (!await _introduced.future) return stream.close();
    switch (stream.protocol) {
      case _handOverProtocol:
        unawaited(
          _receiveHandOver(
            stream,
            memory: _memory,
            from: peer,
            maxWhat: maxHandOver,
            offer: () => _offers.hasListener ? _offers.add : null,
          ),
        );
      case _fateProtocol:
        unawaited(_answerFate(stream, _memory));
      default:
        stream.close(CloseReason.refused);
    }
  }

  Future<void> _hear(MuxStream stream) async {
    try {
      final id = await stream.receive();
      final name = stream.metadata;
      if (id == null || id.length > _maxInfo || name.length > _maxInfo) {
        throw const FormatException();
      }
      if (!_heard.isCompleted) {
        _heard.complete(
          InstanceInfo(id: utf8.decode(id), name: utf8.decode(name)),
        );
      }
    } on FormatException {
      stream.close(CloseReason.refused, 'too much');
      if (!_heard.isCompleted) {
        _heard.completeError(
          const StreamEnded('broken', 'the other end says too much of itself'),
        );
      }
      unawaited(close());
    } on StreamEnded {
      // The link ended; connect hears it from the link.
    } finally {
      stream.close();
    }
  }

  void _introduce(bool given) {
    if (!_introduced.isCompleted) _introduced.complete(given);
  }

  void _wake() {
    final arrived = _arrived;
    _arrived = Completer();
    arrived.complete();
  }

  void _lose(String why) {
    if (_why != null) return;
    _why = why;
    unawaited(_listen.cancel());
    // An error before the end, so every stream's reader sees the link lost rather than an end in order.
    _feed.addError(const StreamEnded('link-lost'));
    unawaited(_feed.close());
    unawaited(_channel.close().catchError((Object _) {}));
    if (!_heard.isCompleted) {
      final error = _channelError;
      _heard.completeError(
        error is StreamEnded
            ? error
            : const StreamEnded(
                'link-lost',
                'the channel ended before the other end said who it is',
              ),
      );
      // Nobody but connect awaits it.
      unawaited(_heard.future.then<void>((_) {}, onError: (Object _) {}));
    }
    _introduce(false);
    _ended.complete(why);
    unawaited(_offers.close());
    _wake();
  }
}

/// A stream waiting to be opened, which the one who asked may give up.
final class _OpenTurn {
  _OpenTurn(this.protocol, this.metadata);

  final String protocol;
  final Uint8List? metadata;
  final stream = Completer<MuxStream>();
  bool cancelled = false;
}
