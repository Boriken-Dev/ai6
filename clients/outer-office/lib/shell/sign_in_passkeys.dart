import 'package:caney/sign_in.dart';
import 'package:flutter/foundation.dart';

/// The gateway would refuse this device's passkey answer: the origin it states is not the one the
/// gateway was reached at.
class PasskeyOriginRefused implements Exception {
  const PasskeyOriginRefused();

  @override
  String toString() =>
      'The passkey would state an origin the gateway does not know.';
}

/// [inner], the device's own passkey support, for a gateway at [origin].
///
/// A browser states the page's own origin. Windows has the app write it into the signed data, so
/// it is [origin], the one the gateway's `public_origin` names, instead of caney's default
/// `https://` and the relying party id (which differs under a parent domain or a port). macOS
/// states `https://` and the relying party id itself, so a gateway whose origin is another is
/// refused here, before the person is asked. A desktop build needs https either way.
class GatewayPasskeys implements PasskeyAuthenticator {
  GatewayPasskeys(
    this.inner,
    this.origin, {
    bool? web,
    TargetPlatform? platform,
  }) : _web = web ?? kIsWeb,
       _platform = platform ?? defaultTargetPlatform;

  final PasskeyAuthenticator inner;
  final Uri origin;
  final bool _web;
  final TargetPlatform _platform;

  @override
  bool get available => inner.available && (_web || origin.scheme == 'https');

  @override
  Future<PasskeyAssertion> get(PasskeyRequest request) {
    if (_web) return inner.get(request);
    if (_platform == TargetPlatform.macOS &&
        origin.origin != 'https://${request.rpId}') {
      throw const PasskeyOriginRefused();
    }
    return inner.get(
      PasskeyRequest(
        challenge: request.challenge,
        rpId: request.rpId,
        allowCredentials: request.allowCredentials,
        userVerification: request.userVerification,
        timeout: request.timeout,
        origin: origin.origin,
      ),
    );
  }
}
