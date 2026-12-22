import 'package:flutter/foundation.dart';

import 'passkey_stub.dart'
    if (dart.library.js_interop) 'passkey_web.dart'
    if (dart.library.io) 'passkey_io.dart'
    as platform;

/// What a server asks of the authenticator (WebAuthn's `PublicKeyCredentialRequestOptions`); every binary value is base64url.
@immutable
class PasskeyRequest {
  const PasskeyRequest({
    required this.challenge,
    this.rpId,
    this.allowCredentials = const [],
    this.userVerification = 'preferred',
    this.timeout,
    this.origin,
  });

  final String challenge;

  /// The relying party id; the page's host when null. A desktop app has no page, so it must name it.
  final String? rpId;

  /// The origin written into `clientDataJSON` where the app builds it (Windows): `https://` and [rpId] when null. The
  /// browser and macOS state their own.
  final String? origin;

  /// Credential ids the server accepts; empty lets the authenticator offer any it holds for the site.
  final List<String> allowCredentials;

  /// `required`, `preferred` or `discouraged`.
  final String userVerification;
  final Duration? timeout;
}

/// What the authenticator answered; every binary value is base64url, as a server verifying it expects.
@immutable
class PasskeyAssertion {
  const PasskeyAssertion({
    required this.id,
    required this.rawId,
    required this.authenticatorData,
    required this.clientDataJson,
    required this.signature,
    this.userHandle,
  });

  final String id;
  final String rawId;
  final String authenticatorData;
  final String clientDataJson;
  final String signature;
  final String? userHandle;
}

/// The person dismissed the prompt, or the authenticator held no credential for the site.
class PasskeyCancelled implements Exception {
  const PasskeyCancelled([this.message = 'cancelled']);

  final String message;

  @override
  String toString() => 'PasskeyCancelled: $message';
}

/// Passkeys through the platform: `navigator.credentials.get` in a browser, webauthn.dll on Windows, AuthenticationServices
/// on macOS; Linux has no platform API.
abstract interface class PasskeyAuthenticator {
  /// This platform's: [available] on the web where the browser has WebAuthn, on Windows with webauthn.dll and on macOS.
  static PasskeyAuthenticator get platform => _platform;

  static final PasskeyAuthenticator _platform = createPlatformAuthenticator();

  /// Whether [get] can run here.
  bool get available;

  /// Asks the authenticator to sign [request]. Throws [PasskeyCancelled] when the person dismissed it, [UnsupportedError]
  /// when not [available].
  Future<PasskeyAssertion> get(PasskeyRequest request);
}

/// The authenticator of the platform the app runs on.
PasskeyAuthenticator createPlatformAuthenticator() =>
    platform.createAuthenticator();
