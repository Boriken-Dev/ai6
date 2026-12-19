import 'passkey_credentials.dart';

/// Desktop has no WebAuthn API: passkeys are a web sign-in.
PasskeyCredentials platformPasskeyCredentials() => const _None();

class _None implements PasskeyCredentials {
  const _None();

  @override
  bool get available => false;

  @override
  Future<String> get(String options) =>
      Future.error(const PasskeyRefused('Passkeys are a web sign-in.'));

  @override
  Future<String> create(String options) =>
      Future.error(const PasskeyRefused('Passkeys are a web sign-in.'));
}
