import 'dart:convert';

import 'package:caney/sign_in.dart';
import 'package:http/http.dart' as http;

import '../main.dart';
import 'oo_freshness.dart' show ooClock;
import 'sign_in_passkeys.dart';

/// The gateway's sign-in routes, as caney's [SignInFlow] calls them. The board keeps the waiting
/// sign-in's token, its methods and its end in memory; this keeps nothing, and drops the token
/// before it answers `ended`.
class OoSignInBackend extends SignInBackend {
  OoSignInBackend(this.board);

  final MissionBoard board;

  @override
  Future<SignInOffer?> offer() async {
    if (board.accessToken != null) return null;
    if (board.pendingSignIn != null) {
      // A page loaded again in the middle of a step takes it back; one that ran out begins.
      final left = board.pendingEnds?.difference(ooClock());
      if (left == null || left > Duration.zero) {
        return SignInOffer(
          methods: board.pendingMethods,
          next: true,
          endsIn: left,
        );
      }
      board.cancelPendingSignIn();
    }
    final response = await board.gatewayClient.get(
      board.apiOrigin.resolve('/v1/auth/methods'),
    );
    // A gateway that does not answer the route (a proxy that does not pass it) still takes a
    // password; a try then finds out.
    if (response.statusCode != 200) {
      return const SignInOffer(methods: ['password']);
    }
    final body = jsonDecode(response.body) as Map<String, dynamic>;
    return SignInOffer(methods: (body['methods'] as List<dynamic>).cast());
  }

  @override
  Future<SignInAnswer> password(String account, String password) =>
      _step({'name': account.trim(), 'secret': password});

  @override
  Future<SignInAnswer> code(String code, {required bool recovery}) async {
    final pending = board.pendingSignIn;
    if (pending == null) return const SignInDenied('ended');
    return _step({
      'pending': pending,
      'method': recovery ? 'recovery_code' : 'totp',
      'secret': code.trim(),
    });
  }

  @override
  Future<SignInAnswer> proxy() => _step(const {}, proxy: true);

  @override
  Future<SignInAnswer> passkey(PasskeyAuthenticator authenticator) async {
    final pending = board.pendingSignIn;
    final http.Response asked;
    try {
      asked = await board.gatewayClient.post(
        board.apiOrigin.resolve('/v1/auth/passkey/challenge'),
        headers: {'content-type': 'application/json'},
        body: jsonEncode({'pending': ?pending}),
      );
    } on Object {
      return const SignInDenied('unreachable');
    }
    if (asked.statusCode != 200) return _answer(asked, later: pending != null);
    final String challenge;
    final PasskeyAssertion assertion;
    try {
      final body = jsonDecode(asked.body) as Map<String, dynamic>;
      challenge = body['challenge'] as String;
      final options = jsonDecode(body['options'] as String);
      assertion = await authenticator.get(
        PasskeyRequest.fromJson(options as Map<String, Object?>),
      );
    } on PasskeyOriginRefused {
      return const SignInDenied('passkey_origin');
    } on PasskeyCancelled {
      rethrow;
    } on Object {
      return const SignInDenied('passkey_unusable');
    }
    return _step({
      'pending': ?pending,
      'method': 'passkey',
      'challenge': challenge,
      'secret': jsonEncode(assertion.toJson()),
    });
  }

  @override
  Future<void> startAgain() async => board.cancelPendingSignIn();

  Future<SignInAnswer> _step(
    Map<String, Object?> body, {
    bool proxy = false,
  }) async {
    try {
      final response = await board.signInStep(body);
      return _answer(response, later: body['pending'] != null, proxy: proxy);
    } on Object {
      return const SignInDenied('unreachable');
    }
  }

  /// What a gateway's answer to a step means. A refusal that names its `reason` (the words of
  /// coqui-access-signin's `Refusal`) says it; one that does not is told by its status, and a
  /// `401` at a later step is a wrong code or a sign-in that is gone, which the words say.
  SignInAnswer _answer(
    http.Response response, {
    required bool later,
    bool proxy = false,
  }) {
    switch (response.statusCode) {
      case 201:
        return const SignInDone();
      case 202:
        return SignInMore(
          SignInOffer(
            methods: board.pendingMethods,
            next: true,
            endsIn: board.pendingEnds?.difference(ooClock()),
          ),
        );
    }
    final reason = _reason(response);
    if (reason == 'ended') board.cancelPendingSignIn();
    final wait = int.tryParse(response.headers['retry-after'] ?? '');
    // A hold counts down from its Retry-After, whatever else the refusal says.
    if (response.statusCode == 429 && wait != null && wait > 0) {
      return SignInHeld(wait);
    }
    // A gateway that is busy checking passwords says when to try again; the person's password
    // was not judged, so it is no refusal of it.
    if (response.statusCode == 503 &&
        reason == 'unavailable' &&
        wait != null &&
        wait > 0) {
      return SignInHeld(wait, reason: 'busy');
    }
    if (reason != null) return SignInDenied(reason);
    return switch (response.statusCode) {
      429 => const SignInDenied('try_later'),
      403 => const SignInDenied('origin'),
      401 when later => const SignInDenied('failed_or_ended'),
      401 => const SignInDenied('failed'),
      >= 500 => const SignInDenied('unavailable'),
      // Whatever else a proxy sign-in meets is the proxy not vouching for the person.
      _ when proxy => const SignInDenied('failed'),
      final status => SignInDenied('http_$status'),
    };
  }

  /// The `reason` a refusal names, when its body is JSON with one.
  static String? _reason(http.Response response) {
    try {
      final body = jsonDecode(response.body);
      return body is Map && body['reason'] is String
          ? body['reason'] as String
          : null;
    } on FormatException {
      return null;
    }
  }
}
