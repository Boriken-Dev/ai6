import 'dart:convert';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';
import 'dart:typed_data';

import 'package:web/web.dart' as web;

import 'passkey.dart';

PasskeyAuthenticator createAuthenticator() => _BrowserPasskeys();

const _urlSafe = Base64Codec.urlSafe();

String _encode(JSArrayBuffer buffer) =>
    _urlSafe.encode(buffer.toDart.asUint8List()).replaceAll('=', '');

JSArrayBuffer _buffer(String value) {
  final padded = value.padRight((value.length + 3) ~/ 4 * 4, '=');
  return Uint8List.fromList(_urlSafe.decode(padded)).buffer.toJS;
}

final class _BrowserPasskeys implements PasskeyAuthenticator {
  @override
  bool get available =>
      globalContext.has('PublicKeyCredential') &&
      (web.window.navigator as JSObject).has('credentials');

  @override
  Future<PasskeyAssertion> get(PasskeyRequest request) async {
    if (!available) {
      throw UnsupportedError('This browser has no WebAuthn.');
    }
    final publicKey = web.PublicKeyCredentialRequestOptions(
      challenge: _buffer(request.challenge),
      userVerification: request.userVerification,
      allowCredentials: [
        for (final id in request.allowCredentials)
          web.PublicKeyCredentialDescriptor(
            type: 'public-key',
            id: _buffer(id),
          ),
      ].toJS,
    );
    if (request.rpId != null) publicKey.rpId = request.rpId!;
    final timeout = request.timeout;
    if (timeout != null) publicKey.timeout = timeout.inMilliseconds;
    final JSAny? credential;
    try {
      credential = await web.window.navigator.credentials
          .get(web.CredentialRequestOptions(publicKey: publicKey))
          .toDart;
    } on Object catch (error) {
      final name = error.isA<web.DOMException>()
          ? (error as web.DOMException).name
          : '';
      if (name == 'NotAllowedError' || name == 'AbortError') {
        throw PasskeyCancelled(name);
      }
      rethrow;
    }
    if (credential == null) throw const PasskeyCancelled('no credential');
    final key = credential as web.PublicKeyCredential;
    final response = key.response as web.AuthenticatorAssertionResponse;
    final handle = response.userHandle;
    return PasskeyAssertion(
      id: key.id,
      rawId: _encode(key.rawId),
      authenticatorData: _encode(response.authenticatorData),
      clientDataJson: _encode(response.clientDataJSON),
      signature: _encode(response.signature),
      userHandle: handle == null ? null : _encode(handle),
    );
  }
}
