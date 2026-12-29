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

/// The gateway asked for a passkey of a site it is not.
class PasskeySiteRefused implements Exception {
  const PasskeySiteRefused();

  @override
  String toString() => 'The gateway asked for a passkey of another site.';
}

/// [inner], the device's own passkey support, for a gateway at [origin].
///
/// A browser holds the relying party id to the page's own host or a domain above it. No desktop
/// does, so it is held here: a gateway has no passkey of another site signed.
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
    final rpId = request.rpId;
    if (rpId != null && !_covers(rpId.toLowerCase(), origin.host)) {
      throw const PasskeySiteRefused();
    }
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

  /// Whether [rpId] is [host] or a domain above it, a top-level one never.
  static bool _covers(String rpId, String host) =>
      rpId == host ||
      (rpId.contains('.') &&
          host.endsWith('.$rpId') &&
          !RegExp(r'^[\d.]+$').hasMatch(host));
}
