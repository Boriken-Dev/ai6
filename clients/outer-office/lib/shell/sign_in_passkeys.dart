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
/// macOS states `https://` and the relying party id as the origin, whatever the request says, so a
/// gateway reached at another one is refused here, before the person is asked. A desktop build needs
/// https; a browser decides for itself.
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
    if (!_web &&
        _platform == TargetPlatform.macOS &&
        origin.origin != 'https://${request.rpId}') {
      throw const PasskeyOriginRefused();
    }
    return inner.get(request);
  }
}
