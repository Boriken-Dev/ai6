import 'dart:async';
import 'dart:js_interop';
import 'dart:typed_data';

import 'package:web/web.dart' as web;

import 'checks.dart';
import 'limits.dart';

/// Fetches [uri] in a browser, reading no more than [limits] allow and flagging cross-origin read refusals by
/// [PictureFailure.corsBlocked]. It is aborted when [unwanted] completes, or when nothing comes for [quiet]; [heard] is
/// told as anything does. The page's address is not sent with it. Never logs [uri] or [headers].
Future<Uint8List> platformFetchPictureBytes(
  Uri uri,
  Map<String, String> headers,
  PictureLimits limits, {
  Future<void>? unwanted,
  Duration quiet = const Duration(seconds: 30),
  void Function()? heard,
}) async {
  final abort = web.AbortController();
  var stopped = false;
  var answered = false;
  void stop() {
    stopped = true;
    abort.abort();
  }

  unawaited(unwanted?.then((_) => stop()));
  Timer? silence;
  void wait() {
    silence?.cancel();
    silence = Timer(quiet, stop);
  }

  void came() {
    wait();
    heard?.call();
  }

  wait();
  try {
    final sent = web.Headers();
    headers.forEach((name, value) => sent.append(name, value));
    final response = await web.window
        .fetch(
          uri.toString().toJS,
          web.RequestInit(
            headers: sent,
            signal: abort.signal,
            referrerPolicy: 'no-referrer',
          ),
        )
        .toDart;
    answered = true;
    came();
    if (!response.ok) {
      throw PictureFailureException(
        PictureFailure(
          kind: PictureFailureKind.loadFailed,
          statusCode: response.status,
        ),
      );
    }
    final length = int.tryParse(response.headers.get('content-length') ?? '');
    final declared = length == null ? null : limits.checkBytes(length);
    if (declared != null) throw PictureFailureException(declared);

    final read = BytesBuilder(copy: false);
    final body = response.body;
    if (body != null) {
      final reader = body.getReader() as web.ReadableStreamDefaultReader;
      while (true) {
        final part = await reader.read().toDart;
        if (part.done) break;
        came();
        read.add((part.value! as JSUint8Array).toDart);
        final over = limits.checkBytes(read.length);
        if (over != null) throw PictureFailureException(over);
      }
    }
    if (read.isEmpty) {
      throw const PictureFailureException(
        PictureFailure(kind: PictureFailureKind.unreadable),
      );
    }
    return read.takeBytes();
  } on PictureFailureException {
    abort.abort();
    rethrow;
  } on Object {
    // A page is not told a refused read from a server it could not reach.
    final other =
        (uri.isScheme('http') || uri.isScheme('https')) &&
        Uri.base.hasAuthority &&
        uri.origin != Uri.base.origin;
    throw PictureFailureException(
      PictureFailure(
        kind: PictureFailureKind.loadFailed,
        corsBlocked: other && !answered && !stopped,
      ),
    );
  } finally {
    silence?.cancel();
  }
}
