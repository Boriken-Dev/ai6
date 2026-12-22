import 'package:flutter/foundation.dart';

import 'passkey_codec.dart' show decodeBase64Url;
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

  /// Reads WebAuthn's `PublicKeyCredentialRequestOptionsJSON` (what a server's WebAuthn library sends), with or without the
  /// outer `publicKey` of `CredentialRequestOptions`.
  ///
  /// Throws a [FormatException] naming a member that is not valid, or that the request says and this class does not carry
  /// (a non-empty `extensions`, any member not listed in the specification), never dropping it. Only `hints` and a credential's
  /// `transports` are ignored: to the specification both are hints. The message names members, never their values.
  factory PasskeyRequest.fromJson(Map<String, Object?> json) {
    var options = json;
    if (json['publicKey'] case final Map<String, Object?> inner) {
      for (final MapEntry(:key, :value) in json.entries) {
        if (key != 'publicKey' && value != null) {
          throw FormatException(
            'The request has a member this app does not carry: $key.',
          );
        }
      }
      options = inner;
    }
    const known = {
      'challenge',
      'timeout',
      'rpId',
      'allowCredentials',
      'userVerification',
      'hints',
      'extensions',
    };
    for (final name in options.keys) {
      if (!known.contains(name)) {
        throw FormatException(
          'The request has a member this app does not carry: $name.',
        );
      }
    }
    final extensions = options['extensions'];
    if (extensions != null) {
      if (extensions is! Map) {
        throw const FormatException(
          'The request\'s extensions is not an object.',
        );
      }
      if (extensions.isNotEmpty) {
        throw FormatException(
          'The request asks for extensions this app does not carry: ${extensions.keys.join(', ')}.',
        );
      }
    }
    final challenge = options['challenge'];
    if (challenge is! String || !_isBase64Url(challenge)) {
      throw const FormatException(
        'The request\'s challenge is missing or is not base64url.',
      );
    }
    final timeout = options['timeout'];
    if (timeout != null && timeout is! int) {
      throw const FormatException(
        'The request\'s timeout is not a whole number of milliseconds.',
      );
    }
    final rpId = options['rpId'];
    if (rpId != null && rpId is! String) {
      throw const FormatException('The request\'s rpId is not a string.');
    }
    final verification = options['userVerification'];
    if (verification != null &&
        verification != 'required' &&
        verification != 'preferred' &&
        verification != 'discouraged') {
      throw const FormatException(
        'The request\'s userVerification is not required, preferred or discouraged.',
      );
    }
    final allow = options['allowCredentials'];
    if (allow != null && allow is! List) {
      throw const FormatException(
        'The request\'s allowCredentials is not a list.',
      );
    }
    final ids = <String>[];
    for (final (index, entry) in ((allow as List?) ?? const []).indexed) {
      if (entry is! Map) {
        throw FormatException('allowCredentials[$index] is not an object.');
      }
      for (final name in entry.keys) {
        if (name != 'type' && name != 'id' && name != 'transports') {
          throw FormatException(
            'allowCredentials[$index] has a member this app does not carry: $name.',
          );
        }
      }
      if (entry['type'] != 'public-key') {
        throw FormatException(
          'allowCredentials[$index] has a type other than public-key.',
        );
      }
      final id = entry['id'];
      if (id is! String || !_isBase64Url(id)) {
        throw FormatException(
          'allowCredentials[$index] has an id that is missing or not base64url.',
        );
      }
      ids.add(id);
    }
    return PasskeyRequest(
      challenge: challenge,
      rpId: rpId as String?,
      allowCredentials: ids,
      userVerification: (verification as String?) ?? 'preferred',
      timeout: timeout == null ? null : Duration(milliseconds: timeout as int),
    );
  }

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

  /// WebAuthn's `AuthenticationResponseJSON`, which a server's WebAuthn library reads; encode it with `jsonEncode`.
  Map<String, Object?> toJson() => {
    'id': id,
    'rawId': rawId,
    'response': {
      'clientDataJSON': clientDataJson,
      'authenticatorData': authenticatorData,
      'signature': signature,
      'userHandle': ?userHandle,
    },
    'clientExtensionResults': <String, Object?>{},
    'type': 'public-key',
  };
}

bool _isBase64Url(String value) {
  try {
    decodeBase64Url(value);
    return true;
  } on FormatException {
    return false;
  }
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
