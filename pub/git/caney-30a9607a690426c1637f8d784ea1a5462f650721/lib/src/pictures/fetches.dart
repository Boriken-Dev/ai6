import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

import 'fetch_io.dart' if (dart.library.js_interop) 'fetch_web.dart';
import 'limits.dart';

/// Gets a picture's bytes for [AppPicture.address] in place of caney's own request: the app's client, its sign-in or
/// a scheme of its own. [unwanted] completes when no picture wants them any more, or its time is up: end the request
/// then. What it throws is shown as [PictureFailureKind.loadFailed] and is not logged.
typedef PictureFetcher = Future<Uint8List> Function(
  Uri address,
  Map<String, String> headers,
  Future<void> unwanted,
);

const _perOrigin = 6;
const _inAll = 12;

/// How long a request may send nothing and still be one of the [_inAll]; a test lengthens or shortens it.
@visibleForTesting
Duration pictureSilentLimit = const Duration(seconds: 4);

/// The longest a server may be silent; a test shortens it.
@visibleForTesting
Duration pictureQuietLimit = const Duration(seconds: 30);

final _shared = <_Request, PictureFetch>{};
final _queued = <PictureFetch>[];
final _running = <PictureFetch>{};

/// Forgets every request, between tests.
@visibleForTesting
void forgetPictureFetches() {
  for (final fetch in _running) {
    fetch._limit?.cancel();
    fetch._silence?.cancel();
  }
  _shared.clear();
  _queued.clear();
  _running.clear();
}

/// What makes two wants one request.
@immutable
final class _Request {
  const _Request(this.uri, this.headers, this.fetch, this.limits);

  final Uri uri;
  final Map<String, String> headers;
  final PictureFetcher? fetch;

  /// Those of whoever asked first; only its bytes and its time are of the request.
  final PictureLimits limits;

  @override
  bool operator ==(Object other) =>
      other is _Request &&
      other.uri == uri &&
      other.fetch == fetch &&
      other.limits.maxBytes == limits.maxBytes &&
      other.limits.maxFetchTime == limits.maxFetchTime &&
      mapEquals(other.headers, headers);

  @override
  int get hashCode => Object.hash(
    uri,
    fetch,
    limits.maxBytes,
    limits.maxFetchTime,
    Object.hashAllUnordered(
      headers.entries.map((e) => Object.hash(e.key, e.value)),
    ),
  );
}

/// One widget's want of the picture at an address. All who want the same share its [fetch], which ends with the last.
final class PictureWant {
  factory PictureWant(
    Uri address, {
    required Map<String, String> headers,
    required PictureFetcher? fetch,
    required PictureLimits limits,
  }) {
    final request = _Request(address, Map.of(headers), fetch, limits);
    final want = PictureWant._(
      _shared.putIfAbsent(request, () => PictureFetch._(request)),
    );
    want.fetch._wants.add(want);
    return want;
  }

  PictureWant._(this.fetch);

  final PictureFetch fetch;

  /// Where its widget is: 2 on the screen, 1 near it, 0 neither. The waiting are started by it.
  int place = 0;

  void release() {
    if (fetch._wants.remove(this) && fetch._wants.isEmpty) fetch._abandon();
  }
}

/// One request: its bytes are kept while anybody wants them.
final class PictureFetch {
  PictureFetch._(this._request);

  final _Request _request;
  final _wants = <PictureWant>{};

  /// The image cache's keys that wait for these bytes.
  final _keys = <Object>{};
  Completer<Uint8List>? _answer;
  Completer<void>? _unwanted;
  Timer? _limit;
  Timer? _silence;

  /// Silent so long that it is none of the [_inAll]; it is still one of its server's.
  bool _silent = false;

  /// Asked for and not yet answered.
  bool get isPending => _answer != null && !_answer!.isCompleted;

  String get _origin =>
      '${_request.uri.scheme}://${_request.uri.host}:${_request.uri.port}';

  int get _place =>
      _wants.fold(0, (most, want) => want.place > most ? want.place : most);

  /// The bytes, for the image cache's [key]. Where nobody wants them before they come, [key] is let go and this future
  /// never completes.
  Future<Uint8List> bytes(Object key) {
    final answer = _answer;
    if (answer != null) {
      if (!answer.isCompleted) _keys.add(key);
      return answer.future;
    }
    final asked = _answer = Completer<Uint8List>();
    asked.future.ignore();
    _keys.add(key);
    _queued.add(this);
    _pump();
    return asked.future;
  }

  void _start() {
    _running.add(this);
    final unwanted = _unwanted = Completer<void>();
    _limit = Timer(_request.limits.maxFetchTime, () {
      unwanted.complete();
      _fail(_failed);
      _free();
    });
    _heard();
    final own = _request.fetch;
    Future<Uint8List>.sync(
      () => own == null
          ? platformFetchPictureBytes(
              _request.uri,
              _request.headers,
              _request.limits,
              unwanted: unwanted.future,
              quiet: pictureQuietLimit,
              heard: _heard,
            )
          : own(
              _request.uri,
              Map.unmodifiable(_request.headers),
              unwanted.future,
            ),
    ).then(
      (bytes) {
        if (_wants.isNotEmpty && isPending) {
          _keys.clear();
          _answer!.complete(bytes);
        }
        _free();
      },
      onError: (Object error) {
        _fail(error is PictureFailureException ? error : _failed);
        _free();
      },
    );
  }

  /// Something came from the server, or the request began.
  void _heard() {
    if (!_running.contains(this)) return;
    _silent = false;
    _silence?.cancel();
    _silence = Timer(pictureSilentLimit, () {
      _silent = true;
      _pump();
    });
  }

  static const _failed = PictureFailureException(
    PictureFailure(kind: PictureFailureKind.loadFailed),
  );

  /// A failure is not shared with whoever asks next.
  void _fail(PictureFailureException failure) {
    if (_wants.isEmpty || !isPending) return;
    forget();
    _keys.clear();
    _answer!.completeError(failure);
  }

  /// Leaves the next want of the same to ask anew.
  void forget() {
    if (identical(_shared[_request], this)) _shared.remove(_request);
  }

  void _abandon() {
    forget();
    if (!isPending) return;
    // Its place is free at once, though an app's fetch may go on.
    if (!_queued.remove(this) && _running.remove(this)) {
      _limit?.cancel();
      _silence?.cancel();
      _unwanted!.complete();
    }
    for (final key in _keys) {
      PaintingBinding.instance.imageCache.evict(key);
    }
    _keys.clear();
    // Not from here: the other pictures of a page that goes are let go with this one, and none of theirs is to start.
    scheduleMicrotask(_pump);
  }

  void _free() {
    if (!_running.remove(this)) return;
    _limit?.cancel();
    _silence?.cancel();
    _pump();
  }
}

/// Starts what waits and has room: what is on the screen first, then what is near it.
void _pump() {
  while (_running.where((r) => !r._silent).length < _inAll) {
    PictureFetch? next;
    var best = -1;
    for (final fetch in _queued) {
      final origin = fetch._origin;
      if (_running.where((r) => r._origin == origin).length >= _perOrigin) {
        continue;
      }
      if (fetch._place > best) {
        next = fetch;
        best = fetch._place;
      }
    }
    if (next == null) break;
    _queued.remove(next);
    next._start();
  }
}
