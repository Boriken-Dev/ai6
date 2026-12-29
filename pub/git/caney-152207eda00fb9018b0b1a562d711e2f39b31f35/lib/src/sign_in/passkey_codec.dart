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

/// The `rpId` a desktop request needs: there is no page whose host could stand in for it.
String requireRpId(PasskeyRequest request) {
  final rpId = request.rpId;
  if (rpId == null || rpId.isEmpty) {
    throw ArgumentError.value(
      rpId,
      'rpId',
      'A desktop passkey request names its relying party; there is no page host to default to.',
    );
  }
  return rpId;
}

/// `clientDataJSON` of an assertion, as WebAuthn defines it (the server verifies these bytes' hash against the signature).
///
/// The origin is [PasskeyRequest.origin], or `https://` and the relying party id.
Uint8List clientDataJson(PasskeyRequest request, String rpId) {
  final origin = request.origin ?? 'https://$rpId';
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
