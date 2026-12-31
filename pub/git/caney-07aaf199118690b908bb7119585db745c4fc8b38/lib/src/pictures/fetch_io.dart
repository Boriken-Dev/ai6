import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

import 'checks.dart';
import 'limits.dart';

final HttpClient _client = HttpClient()
  ..connectionTimeout = const Duration(seconds: 30);

const _maxRedirects = 5;

const _failed = PictureFailureException(
  PictureFailure(kind: PictureFailureKind.loadFailed),
);

/// Gets [uri], reading no more than [limits] allow and putting nothing of [uri] or [headers] into an error. It hangs up
/// when [unwanted] completes, or when the server is silent for [quiet]. [heard] is told as anything comes from it.
///
/// Redirects are followed here: [headers] stop at the first one that leaves [uri]'s scheme, host and port, which
/// `HttpClient` would do for the sign-in headers it knows and not for the app's own.
Future<Uint8List> platformFetchPictureBytes(
  Uri uri,
  Map<String, String> headers,
  PictureLimits limits, {
  Future<void>? unwanted,
  Duration quiet = const Duration(seconds: 30),
  void Function()? heard,
}) async {
  HttpClientRequest? request;
  StreamSubscription<List<int>>? body;
  final gone = Completer<Never>();
  gone.future.ignore();
  void hangUp() {
    if (gone.isCompleted) return;
    gone.completeError(_failed);
    // Before an answer this closes the connection; after it, cancelling the body does.
    request?.abort();
    body?.cancel();
  }

  unawaited(unwanted?.then((_) => hangUp()));
  Future<T> wait<T>(Future<T> future) => Future.any([future, gone.future]);

  try {
    var at = uri;
    var trusted = true;
    for (var redirects = 0; redirects <= _maxRedirects; redirects++) {
      request = null;
      request = await wait(
        _client.getUrl(at).then((opened) {
          if (gone.isCompleted) opened.abort();
          return opened;
        }),
      ).timeout(quiet);
      request.followRedirects = false;
      if (trusted) headers.forEach(request.headers.set);
      final response = await wait(request.close()).timeout(quiet);
      heard?.call();
      final status = response.statusCode;
      final to = response.headers.value(HttpHeaders.locationHeader);
      if (to != null && const [301, 302, 303, 307, 308].contains(status)) {
        await _leave(response);
        at = at.resolve(to);
        // A name and password in an address would be sent as a sign-in.
        if (at.userInfo.isNotEmpty ||
            !(at.isScheme('http') || at.isScheme('https'))) {
          break;
        }
        trusted = trusted && at.origin == uri.origin;
        continue;
      }
      final declared = status < 200 || status >= 300
          ? PictureFailure(
              kind: PictureFailureKind.loadFailed,
              statusCode: status,
            )
          : limits.checkBytes(response.contentLength);
      if (declared != null) {
        await _leave(response);
        throw PictureFailureException(declared);
      }
      final read = BytesBuilder(copy: false);
      final whole = Completer<Uint8List>();
      whole.future.ignore();
      body = response
          .timeout(quiet)
          .listen(
            (chunk) {
              if (whole.isCompleted) return;
              heard?.call();
              read.add(chunk);
              final over = limits.checkBytes(read.length);
              if (over != null) {
                whole.completeError(PictureFailureException(over));
              }
            },
            onError: (Object _) {
              if (!whole.isCompleted) whole.completeError(_failed);
            },
            onDone: () {
              if (!whole.isCompleted) whole.complete(read.takeBytes());
            },
            cancelOnError: true,
          );
      return await wait(whole.future);
    }
    throw _failed;
  } on PictureFailureException {
    rethrow;
  } on Object {
    hangUp();
    throw _failed;
  } finally {
    unawaited(body?.cancel());
  }
}

/// Closes the connection with the body unread.
Future<void> _leave(HttpClientResponse response) =>
    response.listen(null).cancel();
