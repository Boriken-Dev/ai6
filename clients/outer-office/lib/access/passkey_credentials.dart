import 'passkey_credentials_stub.dart'
    if (dart.library.js_interop) 'passkey_credentials_web.dart'
    as platform;

/// The device's WebAuthn: `navigator.credentials.get` and `create`, taking and giving the
/// WebAuthn JSON as text, so the gateway's options and the signed answers pass through unread.
/// Only a browser has it; a fake stands in for it in tests.
abstract interface class PasskeyCredentials {
  /// Whether this build can ask the device for a passkey.
  bool get available;

  /// Signs a challenge: [options] is `POST /v1/auth/passkey/challenge`'s `options`, the answer
  /// is the credential as JSON text.
  Future<String> get(String options);

  /// Makes a passkey: [options] is `POST /v1/user/passkeys/begin`'s `options`, the answer is
  /// the credential as JSON text.
  Future<String> create(String options);
}

/// The device would not, or could not, make or use a passkey: the person cancelled, or no
/// authenticator answered.
class PasskeyRefused implements Exception {
  const PasskeyRefused(this.reason);

  final String reason;

  @override
  String toString() => reason;
}

/// This build's own: the browser's on the web, none elsewhere.
PasskeyCredentials platformPasskeyCredentials() =>
    platform.platformPasskeyCredentials();
