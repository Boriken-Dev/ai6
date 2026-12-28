import 'dart:convert';

import 'package:http/http.dart' as http;

import 'negotiator_stub.dart'
    if (dart.library.js_interop) 'negotiator_web.dart'
    if (dart.library.io) 'negotiator_io.dart'
    as platform;

/// Signs in to Universal Exports with the Kerberos ticket the person's computer already holds:
/// `POST /v1/auth/negotiate`, by the HTTP `Negotiate` scheme. A fake stands in for it in tests.
abstract class Negotiator {
  const Negotiator();

  /// Whether this build can send a ticket to the gateway at [api].
  bool usable(Uri api);

  /// Whether a try the gateway does not take may make the system ask the person for a password.
  bool get mayPrompt;

  /// Sends the ticket, as the next step of [pending] when a sign-in waits, and answers as the
  /// gateway did at the end. A `401` with `WWW-Authenticate` is one that never got a ticket.
  ///
  /// Throws a [NegotiateFailure] when it ended on this side, and what [client] throws when the
  /// gateway cannot be reached.
  Future<http.Response> signIn(http.Client client, Uri api, {String? pending});
}

/// Why no ticket was sent, or the gateway's answer to it was not taken: [reason] is a word the
/// sign-in page has a sentence for.
class NegotiateFailure implements Exception {
  const NegotiateFailure(this.reason);

  /// The computer has no ticket for the gateway.
  static const noTicket = NegotiateFailure('no_ticket');

  /// The server did not prove that it is the service the ticket was for.
  static const unproven = NegotiateFailure('server_unproven');

  final String reason;

  @override
  String toString() => 'NegotiateFailure($reason)';
}

/// Remembers that the person signed out, for as long as the window or the browser's tab lives.
abstract interface class SignOutMark {
  bool get isSet;
  void put();
  void clear();
}

/// A mark in memory, for an app whose window is its life.
class MemoryMark implements SignOutMark {
  @override
  bool isSet = false;

  @override
  void put() => isSet = true;

  @override
  void clear() => isSet = false;
}

/// This build's own: the browser's on the web, Windows' on its desktop, none elsewhere. [spn] is
/// `[unex] spn`, which a browser does not take.
Negotiator platformNegotiator({String? spn}) =>
    platform.platformNegotiator(spn);

SignOutMark platformSignOutMark() => platform.platformSignOutMark();

/// A build that can send no ticket.
class NoNegotiator extends Negotiator {
  const NoNegotiator();

  @override
  bool usable(Uri api) => false;

  @override
  bool get mayPrompt => false;

  @override
  Future<http.Response> signIn(
    http.Client client,
    Uri api, {
    String? pending,
  }) => Future.error(NegotiateFailure.noTicket);
}

/// A browser's: it answers the gateway's challenge itself, with a ticket when it trusts the page's
/// site. One that does not leaves the challenge as the answer, or first asks for a password.
class BrowserNegotiator extends Negotiator {
  const BrowserNegotiator();

  @override
  bool usable(Uri api) => api.scheme == 'https';

  @override
  bool get mayPrompt => true;

  @override
  Future<http.Response> signIn(
    http.Client client,
    Uri api, {
    String? pending,
  }) => client.post(
    api.resolve('/v1/auth/negotiate'),
    headers: const {'content-type': 'application/json'},
    body: jsonEncode({'pending': ?pending}),
  );
}
