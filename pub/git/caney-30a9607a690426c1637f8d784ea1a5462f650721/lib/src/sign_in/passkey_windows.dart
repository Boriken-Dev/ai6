import 'dart:typed_data';

import 'passkey.dart';
import 'passkey_codec.dart';

/// `WEBAUTHN_USER_VERIFICATION_REQUIREMENT_*` of webauthn.h.
const webAuthnUserVerificationRequired = 1;
const webAuthnUserVerificationPreferred = 2;
const webAuthnUserVerificationDiscouraged = 3;

/// The timeout asked of Windows when the request names none.
const webAuthnDefaultTimeoutMs = 60000;

/// What `WebAuthNAuthenticatorGetAssertion` is given, in plain bytes and numbers: the Windows API takes the client data
/// (`WEBAUTHN_CLIENT_DATA`), the relying party id and `WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS`.
class WebAuthnGetRequest {
  const WebAuthnGetRequest({
    required this.rpId,
    required this.clientDataJson,
    required this.timeoutMs,
    required this.userVerification,
    required this.credentialIds,
  });

  final String rpId;
  final Uint8List clientDataJson;
  final int timeoutMs;

  /// A `WEBAUTHN_USER_VERIFICATION_REQUIREMENT_*` value.
  final int userVerification;

  /// The credentials the server accepts; empty lets the person pick any passkey held for [rpId].
  final List<Uint8List> credentialIds;
}

/// A `WEBAUTHN_ASSERTION`'s bytes.
class WebAuthnAssertion {
  const WebAuthnAssertion({
    required this.credentialId,
    required this.authenticatorData,
    required this.signature,
    this.userHandle,
  });

  final Uint8List credentialId;
  final Uint8List authenticatorData;
  final Uint8List signature;
  final Uint8List? userHandle;
}

/// An HRESULT webauthn.dll returned.
class WebAuthnError implements Exception {
  const WebAuthnError(this.hresult);

  final int hresult;

  @override
  String toString() =>
      'WebAuthnError: 0x${(hresult & 0xFFFFFFFF).toRadixString(16)}';
}

/// The call into webauthn.dll; [WebAuthnError] on a failed HRESULT.
typedef WebAuthnGetAssertion = Future<WebAuthnAssertion> Function(
  WebAuthnGetRequest request,
);

/// `NTE_USER_CANCELLED` (also a timeout), `HRESULT_FROM_WIN32(ERROR_CANCELLED)` and `NTE_NOT_FOUND`.
const _cancelled = {0x80090036, 0x800704C7, 0x80090011};

/// Passkeys through Windows' WebAuthn API (webauthn.dll), the dialog Windows Hello shows.
///
/// [call] is the seam to the DLL; the mapping of [PasskeyRequest] to [WebAuthnGetRequest] and back is here, in plain Dart.
final class WindowsPasskeys implements PasskeyAuthenticator {
  const WindowsPasskeys({required this.available, required this.call});

  @override
  final bool available;

  final WebAuthnGetAssertion call;

  @override
  Future<PasskeyAssertion> get(PasskeyRequest request) async {
    if (!available) {
      throw UnsupportedError('This Windows has no webauthn.dll.');
    }
    final native = mapWindowsRequest(request);
    final WebAuthnAssertion answer;
    try {
      answer = await call(native);
    } on WebAuthnError catch (error) {
      if (_cancelled.contains(error.hresult & 0xFFFFFFFF)) {
        throw PasskeyCancelled(error.toString());
      }
      rethrow;
    }
    return mapWindowsAssertion(answer, native.clientDataJson);
  }
}

/// [request] as the Windows call takes it.
WebAuthnGetRequest mapWindowsRequest(PasskeyRequest request) {
  // Windows compares nothing: what a browser checks is checked here, before the person is asked.
  final origin = request.origin;
  if (origin == null) {
    throw ArgumentError.notNull('origin');
  }
  return WebAuthnGetRequest(
    rpId: siteOf(request, origin: origin),
    clientDataJson: clientDataJson(request, statedOrigin(origin)),
    timeoutMs: request.timeout?.inMilliseconds ?? webAuthnDefaultTimeoutMs,
    userVerification: switch (request.userVerification) {
      'required' => webAuthnUserVerificationRequired,
      'preferred' => webAuthnUserVerificationPreferred,
      'discouraged' => webAuthnUserVerificationDiscouraged,
      final other => throw ArgumentError.value(
        other,
        'userVerification',
        'Expected required, preferred or discouraged.',
      ),
    },
    credentialIds: [
      for (final id in request.allowCredentials) decodeBase64Url(id),
    ],
  );
}

/// What Windows answered, with the client data it signed, as [PasskeyAssertion] carries it.
PasskeyAssertion mapWindowsAssertion(
  WebAuthnAssertion answer,
  Uint8List clientData,
) {
  final id = encodeBase64Url(answer.credentialId);
  final handle = answer.userHandle;
  return PasskeyAssertion(
    id: id,
    rawId: id,
    authenticatorData: encodeBase64Url(answer.authenticatorData),
    clientDataJson: encodeBase64Url(clientData),
    signature: encodeBase64Url(answer.signature),
    userHandle: handle == null || handle.isEmpty
        ? null
        : encodeBase64Url(handle),
  );
}
