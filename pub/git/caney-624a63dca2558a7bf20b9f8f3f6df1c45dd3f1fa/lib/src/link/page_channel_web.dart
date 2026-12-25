import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';
import 'dart:math';
import 'dart:typed_data';

import 'package:cabuya/cabuya.dart';
import 'package:web/web.dart' as web;

import 'channel.dart';

// The pairing over a BroadcastChannel, which every page of the origin on that name hears. Each end has a token of its own and
// every message names who sent it and whom it is for. The first end (the one that made the name) waits; the other says `join`
// until the first answers `welcome`; the first pairs with the first end that joins and answers `taken` to any other; an end paired
// with one that hears a `welcome` from another answers `taken` too. `data` carries the link's bytes, `bye` ends it; an end that
// joined and goes before it heard a `welcome` says `bye` to all, so that a first end that paired with it lets it go.
const _host = 'host';
const _join = 'join';
const _welcome = 'welcome';
const _taken = 'taken';
const _data = 'data';
const _bye = 'bye';

// A page hidden for minutes may have its timers run once a minute; both ends of such a pair hear each other at least that often.
const _heartbeat = Heartbeat(Duration(seconds: 5), 24);

LinkChannel pageChannel(String name) => _PageChannel(name);

// Whether the page is going: from its pagehide until a pageshow brings it back from the back/forward cache.
var _going = false;
var _watching = false;

void _watchPage() {
  if (_watching) return;
  _watching = true;
  web.window.addEventListener(
    'pagehide',
    ((web.Event _) => _going = true).toJS,
  );
  web.window.addEventListener(
    'pageshow',
    ((web.Event _) => _going = false).toJS,
  );
}

String _token() {
  final random = Random.secure();
  return [
    for (var i = 0; i < 16; i++)
      random.nextInt(256).toRadixString(16).padLeft(2, '0'),
  ].join();
}

final class _PageChannel implements LinkChannel, ChannelTerms {
  _PageChannel(String name)
    : _channel = web.BroadcastChannel('caney.link.$name') {
    _watchPage();
    // One made while the page is going would join and then vanish with it, saying nothing: it ends at once.
    if (_going) {
      _ended = true;
      _channel.close();
      unawaited(_incoming.close());
      return;
    }
    _onMessage = ((web.MessageEvent event) => _heard(event.data)).toJS;
    _onGone = ((web.Event _) => _end()).toJS;
    _onShown = ((web.PageTransitionEvent event) {
      if (event.persisted) _end();
    }).toJS;
    _channel.addEventListener('message', _onMessage);
    // A page put in the back/forward cache, or frozen, says pagehide or freeze: the link ends at both ends then. A channel made
    // while the page was going (in the turns after its pagehide) is in the cache with it and has missed what was said meanwhile:
    // it ends as the page comes back.
    web.window.addEventListener('pagehide', _onGone);
    web.window.addEventListener('pageshow', _onShown);
    web.document.addEventListener('freeze', _onGone);
  }

  final web.BroadcastChannel _channel;
  JSFunction? _onMessage;
  JSFunction? _onGone;
  JSFunction? _onShown;
  final _me = _token();
  final _incoming = StreamController<Uint8List>();
  final _outbox = <Uint8List>[];
  bool? _first;
  String? _peer;
  var _ended = false;

  @override
  MuxLimits get limits => const MuxLimits(heartbeat: _heartbeat);

  @override
  void begin({required bool first}) {
    if (_first != null || _ended) return;
    _first = first;
    _post(first ? _host : _join);
  }

  @override
  Stream<Uint8List> get incoming => _incoming.stream;

  @override
  Future<void> send(Uint8List bytes) async {
    if (_ended) throw const StreamEnded('link-lost');
    final peer = _peer;
    if (peer == null) {
      _outbox.add(Uint8List.fromList(bytes));
    } else {
      _post(_data, to: peer, bytes: bytes);
    }
  }

  @override
  Future<void> close() async => _end();

  void _post(String kind, {String? to, Uint8List? bytes}) {
    final message = JSObject()
      ..['k'] = kind.toJS
      ..['f'] = _me.toJS;
    if (to != null) message['t'] = to.toJS;
    // Structured cloning copies the bytes.
    if (bytes != null) message['b'] = bytes.toJS;
    _channel.postMessage(message);
  }

  void _heard(JSAny? data) {
    if (_ended || data == null || !data.isA<JSObject>()) return;
    final message = data as JSObject;
    final kind = _text(message['k']);
    final from = _text(message['f']);
    final to = _text(message['t']);
    if (kind == null || from == null || from == _me) return;
    final first = _first;
    if (first == null) return;
    final peer = _peer;
    if (to == null) {
      switch (kind) {
        case _host when !first && peer == null:
          _post(_join);
        case _join when first && peer == null:
          _pair(from);
        case _join when first && peer == from:
          _post(_welcome, to: from);
        case _join when first:
          _post(_taken, to: from);
        case _bye when first && peer == from:
          _end(told: true);
      }
      return;
    }
    if (to != _me) return;
    switch (kind) {
      case _welcome when !first && peer == null:
        _pair(from);
      case _welcome when !first && peer != from:
        _post(_taken, to: from);
      case _taken when peer == null || peer == from:
        _end(refused: true);
      case _data when peer == from:
        final bytes = message['b'];
        if (bytes != null && bytes.isA<JSUint8Array>()) {
          _incoming.add((bytes as JSUint8Array).toDart);
        }
      case _bye when peer == from:
        _end(told: true);
    }
  }

  void _pair(String peer) {
    _peer = peer;
    if (_first ?? false) _post(_welcome, to: peer);
    for (final bytes in _outbox) {
      _post(_data, to: peer, bytes: bytes);
    }
    _outbox.clear();
  }

  void _end({bool refused = false, bool told = false}) {
    if (_ended) return;
    _ended = true;
    final peer = _peer;
    if (!told && peer != null) _post(_bye, to: peer);
    if (!told && peer == null && _first == false) _post(_bye);
    _outbox.clear();
    _channel.removeEventListener('message', _onMessage);
    _channel.close();
    web.window.removeEventListener('pagehide', _onGone);
    web.window.removeEventListener('pageshow', _onShown);
    web.document.removeEventListener('freeze', _onGone);
    if (refused) {
      _incoming.addError(
        const StreamEnded('refused', 'the channel has two ends already'),
      );
    }
    unawaited(_incoming.close());
  }

  static String? _text(JSAny? value) => value != null && value.isA<JSString>()
      ? (value as JSString).toDart
      : null;
}
