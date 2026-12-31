import 'package:flutter/services.dart';

import 'passkey.dart';
import 'passkey_codec.dart';

/// The channel caney's macOS plugin answers on (`macos/caney/Sources/caney/CaneyPasskeysPlugin.swift`).
const passkeysChannel = MethodChannel('caney/passkeys');

/// Passkeys through AuthenticationServices (`ASAuthorizationPlatformPublicKeyCredentialProvider`), the sheet macOS shows.
///
/// The plugin builds `clientDataJSON` itself, as the system does; the app needs the Associated Domains entitlement
/// `webcredentials:<rpId>` and the relying party's `apple-app-site-association` naming it.
final class MacosPasskeys implements PasskeyAuthenticator {
  MacosPasskeys({this.channel = passkeysChannel});

  final MethodChannel channel;

  @override
  bool get available => true;

  @override
  Future<PasskeyAssertion> get(PasskeyRequest request) async {
    // Without an origin the system's own check stands: the app's associated domains.
    final origin = request.origin;
    final rpId = origin == null
        ? request.rpId ?? ''
        : siteOf(request, origin: origin);
    if (rpId.isEmpty) {
      throw ArgumentError.notNull('origin');
    }
    final Map<Object?, Object?>? answer;
    try {
      answer = await channel.invokeMapMethod<Object?, Object?>('get', {
        'rpId': rpId,
        'challenge': decodeBase64Url(request.challenge),
        'allowCredentials': [
          for (final id in request.allowCredentials) decodeBase64Url(id),
        ],
        'userVerification': request.userVerification,
      });
    } on PlatformException catch (error) {
      if (error.code == 'cancelled') throw PasskeyCancelled(error.code);
      rethrow;
    } on MissingPluginException {
      throw UnsupportedError('This build has no caney macOS plugin.');
    }
    if (answer == null) throw const PasskeyCancelled('no credential');
    String field(String name) => encodeBase64Url((answer![name]! as Uint8List));
    final handle = answer['userHandle'] as Uint8List?;
    final id = field('credentialId');
    return PasskeyAssertion(
      id: id,
      rawId: id,
      authenticatorData: field('authenticatorData'),
      clientDataJson: field('clientDataJSON'),
      signature: field('signature'),
      userHandle: handle == null || handle.isEmpty
          ? null
          : encodeBase64Url(handle),
    );
  }
}
