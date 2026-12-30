import 'dart:convert';

import 'package:caney/sign_in.dart';
import 'package:flutter/foundation.dart' show ValueNotifier;
import 'package:http/http.dart' as http;

import '../main.dart';
import '../settings/gateway_address.dart';
import '../sso/negotiator.dart';
import 'oo_freshness.dart' show ooClock;
import 'sign_in_passkeys.dart';

/// The gateway's sign-in routes, as caney's [SignInFlow] calls them. The board keeps the waiting
/// sign-in's token, its methods and its end in memory; this keeps nothing, and drops the token
/// before it answers `ended`.
class OoSignInBackend extends SignInBackend {
  OoSignInBackend(this.board);

  final MissionBoard board;

  /// The button that stands for the computer's ticket, which caney has no kind for: that of a
  /// kind without fields the gateway does not offer. Null when the page has none for it.
  final ticketButton = ValueNotifier<SignInMethodKind?>(null);

  static const _ticketMethod = 'negotiate';

  /// What the page offers for the gateway's [methods].
  SignInOffer _offerOf(
    List<String> methods, {
    bool next = false,
    Duration? endsIn,
  }) {
    final ticket =
        methods.contains(_ticketMethod) &&
        board.singleSignOn.usable(board.apiOrigin);
    final button = ticket
        ? const [
            SignInMethodKind.proxy,
            SignInMethodKind.certificate,
          ].where((kind) => !methods.contains(kind.id)).firstOrNull
        : null;
    ticketButton.value = button;
    return SignInOffer(
      methods: [
        for (final method in methods)
          method == _ticketMethod ? button?.id ?? method : method,
      ],
      // A password step names the account, which only a first step's form asks for.
      next: next && !methods.contains('password'),
      endsIn: endsIn,
    );
  }

  @override
  Future<SignInOffer?> offer() async {
    // The flow asks while it is being built, when no listener may be told anything.
    await Future<void>.value();
    if (board.accessToken != null) return null;
    if (board.pendingSignIn != null) {
      // A page loaded again in the middle of a step takes it back; one that ran out begins.
      final left = board.pendingEnds?.difference(ooClock());
      if (left == null || left > Duration.zero) {
        return _offerOf(board.pendingMethods, next: true, endsIn: left);
      }
      board.cancelPendingSignIn();
    }
    final http.Response response;
    try {
      response = await board.gatewayClient.get(
        board.apiOrigin.resolve('/v1/auth/methods'),
      );
    } on Object catch (error) {
      if (isCertificateRefusal(error)) {
        throw SignInDenied(await _certificateReason());
      }
      rethrow;
    }
    // A gateway that does not answer the route (a proxy that does not pass it) still takes a
    // password; a try then finds out.
    if (response.statusCode != 200) {
      return const SignInOffer(methods: ['password']);
    }
    final body = jsonDecode(response.body) as Map<String, dynamic>;
    final methods = (body['methods'] as List<dynamic>).cast<String>();
    if (methods.contains(_ticketMethod) &&
        await board.singleSignOn.triesItself(board.apiOrigin)) {
      switch (await _ticket()) {
        case SignInDone() when board.accessToken != null:
          return null;
        case SignInMore(:final offer):
          return offer;
        // Nobody asked for this try: the page shows what it would have without it. So it does
        // when the gateway ended the sign-in at once.
        case SignInDone() || SignInDenied() || SignInHeld():
          break;
      }
    }
    return _offerOf(methods);
  }

  @override
  Future<SignInAnswer> password(String account, String password) {
    final pending = board.pendingSignIn;
    return _step({
      'pending': ?pending,
      if (pending != null) 'method': 'password',
      'name': account.trim(),
      'secret': password,
    });
  }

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
  Future<SignInAnswer> proxy() => ticketButton.value == SignInMethodKind.proxy
      ? _pressed()
      : _step(const {}, proxy: true);

  @override
  Future<SignInAnswer> certificate() =>
      ticketButton.value == SignInMethodKind.certificate
      ? _pressed()
      : super.certificate();

  Future<SignInAnswer> _pressed() {
    board.singleSignOn.pressed();
    return _ticket();
  }

  /// One try with the computer's ticket.
  Future<SignInAnswer> _ticket() async {
    final later = board.pendingSignIn != null;
    final http.Response response;
    try {
      response = await board.ticketStep();
    } on NegotiateFailure catch (failure) {
      return SignInDenied(failure.reason);
    } on Object {
      return const SignInDenied('unreachable');
    }
    final answer = _answer(response, later: later);
    if (answer is SignInDone || answer is SignInMore) {
      await board.singleSignOn.worked(board.apiOrigin);
    } else if (response.statusCode == 401) {
      await board.singleSignOn.refused(board.apiOrigin);
      // The gateway's challenge is still the answer: the browser sent it no ticket.
      if (response.headers.containsKey('www-authenticate')) {
        return const SignInDenied('ticket_not_sent');
      }
      if (_reason(response) != 'ended') {
        return const SignInDenied('ticket_refused');
      }
    }
    return answer;
  }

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
        PasskeyRequest.fromJson(
          options as Map<String, Object?>,
          origin: board.apiOrigin.origin,
        ),
      );
    } on PasskeyOriginRefused {
      return const SignInDenied('passkey_origin');
    } on PasskeySiteRefused {
      return const SignInDenied('passkey_site');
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
    } on Object catch (error) {
      return SignInDenied(
        isCertificateRefusal(error)
            ? await _certificateReason()
            : 'unreachable',
      );
    }
  }

  /// The page's reason for a refused certificate: `certificate:` and who issued it.
  Future<String> _certificateReason() async =>
      'certificate:${await certificateIssuer(board.apiOrigin) ?? ''}';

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
          _offerOf(
            board.pendingMethods,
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
