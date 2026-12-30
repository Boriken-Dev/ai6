import 'dart:convert';
import 'dart:typed_data';

import 'passkey.dart';

const _urlSafe = Base64Codec.urlSafe();

/// [bytes] as unpadded base64url, the form [PasskeyRequest] and [PasskeyAssertion] carry.
String encodeBase64Url(List<int> bytes) =>
    _urlSafe.encode(bytes).replaceAll('=', '');

/// The bytes of an unpadded or padded base64url [value]; a [FormatException] when it is not base64url.
Uint8List decodeBase64Url(String value) {
  final padded = value.padRight((value.length + 3) ~/ 4 * 4, '=');
  return Uint8List.fromList(_urlSafe.decode(padded));
}

final _base64Url = RegExp(r'^[A-Za-z0-9_-]+={0,2}$');

/// [value] as unpadded base64url, or null when it is empty or not base64url (a `+`, a `/`, a `%` and the like are refused).
String? canonicalBase64Url(String value) {
  if (!_base64Url.hasMatch(value)) return null;
  try {
    return encodeBase64Url(decodeBase64Url(value));
  } on FormatException {
    return null;
  }
}

/// The relying party of a desktop request, checked as a browser checks it against its page: the host of
/// [PasskeyRequest.origin], or a parent domain of it; the host where the request names none.
///
/// A server names the relying party, so without this one that turned bad could have a person sign for another site. Throws
/// [PasskeySiteRefused], also for a server no passkey can belong to: one without https, or at an address of numbers.
String siteOf(PasskeyRequest request, {required String origin}) {
  final server = Uri.parse(statedOrigin(origin));
  final host = server.host;
  final numbers =
      host.contains(':') ||
      RegExp(r'(^|\.)(\d+|0x[0-9a-f]*)\.?$').hasMatch(host);
  final secure = server.scheme == 'https' || host == 'localhost';
  final rpId = request.rpId ?? host;
  // Whole labels, and never the last one alone.
  final parent =
      !rpId.endsWith('.') && rpId.indexOf('.') > 0 && host.endsWith('.$rpId');
  if (numbers || !secure || rpId != host && !parent) {
    throw const PasskeySiteRefused();
  }
  return rpId;
}

/// [origin] as it is signed: scheme, host and a port that is not the scheme's own. An [ArgumentError] for what is no origin.
String statedOrigin(String origin) {
  final uri = Uri.tryParse(origin);
  if (uri == null ||
      uri.scheme != 'https' && uri.scheme != 'http' ||
      uri.host.isEmpty ||
      // What Dart escapes a browser would have turned into something else, or refused.
      uri.host.contains('%') && !uri.host.contains(':') ||
      uri.port < 1 ||
      uri.port > 65535 ||
      uri.userInfo.isNotEmpty ||
      uri.path.length > 1 ||
      uri.hasQuery ||
      uri.hasFragment) {
    throw ArgumentError.value(
      origin,
      'origin',
      'A passkey request states the origin of its server: a scheme, a host in ASCII and a port',
    );
  }
  return uri.origin;
}

/// `clientDataJSON` of an assertion, as WebAuthn defines it (the server verifies these bytes' hash against the signature).
///
/// [origin] is the server's as the app knows it, never one the server's answer named.
Uint8List clientDataJson(PasskeyRequest request, String origin) {
  return Uint8List.fromList(
    utf8.encode(
      jsonEncode({
        'type': 'webauthn.get',
        'challenge': canonicalBase64Url(request.challenge) ?? request.challenge,
        'origin': origin,
        'crossOrigin': false,
      }),
    ),
  );
}
