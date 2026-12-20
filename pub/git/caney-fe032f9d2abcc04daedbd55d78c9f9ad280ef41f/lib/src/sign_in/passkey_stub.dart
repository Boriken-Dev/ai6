import 'passkey.dart';

PasskeyAuthenticator createAuthenticator() => const _Unavailable();

final class _Unavailable implements PasskeyAuthenticator {
  const _Unavailable();

  @override
  bool get available => false;

  @override
  Future<PasskeyAssertion> get(PasskeyRequest request) => Future.error(
    UnsupportedError('Passkeys are not available on this platform yet.'),
  );
}
