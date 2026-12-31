import 'package:flutter/foundation.dart';

import 'model.dart';
import 'passkey.dart';

/// Why a step needs a factor the person has not set up.
enum SignInSetup {
  /// The person may set it up now.
  allowed,

  /// Somebody else must.
  administrator,
}

/// What a server offers at this moment: the methods by the ids it names them with, and where the sign-in is.
@immutable
class SignInOffer {
  const SignInOffer({
    required this.methods,
    this.next = false,
    this.asksAccount = false,
    this.endsIn,
    this.setup,
    this.certificate,
    this.passwordLabel,
    this.passwordTab,
  });

  /// Method ids, in the order to offer them; [SignInMethodKind.fromId] names the ones the app knows.
  final List<String> methods;

  /// A sign-in waits for this step; false: a sign-in begins.
  final bool next;

  /// On a [next] step: the server needs the account and nobody has named it (a ticket, a certificate, a proxy went before), so
  /// a password asks for it, under the step's own countdown and "Start again". False: the server knows whose sign-in waits, and
  /// a password is called with the account typed before, or an empty one. Nothing on a step that begins.
  final bool asksAccount;

  /// How long a waiting sign-in lasts from when this offer arrived. Not counted when null or not positive.
  final Duration? endsIn;

  /// The step needs a factor this person has not set up.
  final SignInSetup? setup;

  /// Whether the request carried a certificate, where the host can tell; null when it cannot.
  final bool? certificate;

  /// What the password field and its tab are called for this offer ("Access key").
  final String? passwordLabel;

  /// What the tab alone is called; [passwordLabel] when null.
  final String? passwordTab;

  @override
  String toString() =>
      'SignInOffer(methods: $methods, next: $next, asksAccount: $asksAccount, endsIn: $endsIn, setup: $setup, certificate: $certificate)';
}

/// What a backend answers to a call.
sealed class SignInAnswer {
  const SignInAnswer();
}

/// Signed in.
final class SignInDone extends SignInAnswer {
  const SignInDone();

  @override
  String toString() => 'SignInDone()';
}

/// The call was accepted and the sign-in goes on with [offer].
final class SignInMore extends SignInAnswer {
  const SignInMore(this.offer);

  final SignInOffer offer;

  @override
  String toString() => 'SignInMore($offer)';
}

/// Refused, for [reason]: a word a program compares (`failed`, `ended`, `unavailable`, ...). An app may add its own. Answered by a
/// method's call, thrown by [SignInBackend.offer] and [SignInBackend.startAgain].
final class SignInDenied extends SignInAnswer implements Exception {
  const SignInDenied(this.reason, {bool ended = false})
    : ended = ended || reason == 'ended';

  final String reason;

  /// The waiting sign-in went with it: the flow starts again and says the reason. Always for the reason `ended`.
  final bool ended;

  @override
  String toString() => 'SignInDenied($reason, ended: $ended)';
}

/// Not now: no attempt for [seconds], with [reason] (`too_many_attempts` when null). Answered or thrown as [SignInDenied] is.
final class SignInHeld extends SignInAnswer implements Exception {
  const SignInHeld(this.seconds, {this.reason, bool ended = false})
    : ended = ended || reason == 'ended';

  final int seconds;
  final String? reason;

  /// The waiting sign-in went with it: the flow starts again and counts on the screen that follows. Always for the reason
  /// `ended`.
  final bool ended;

  @override
  String toString() => 'SignInHeld($seconds, reason: $reason, ended: $ended)';
}

/// The product's own calls for [SignInFlow]. What fails throws. Only [offer] must be written: the others answer
/// [SignInDenied] `not_offered` until a product writes them.
abstract class SignInBackend {
  const SignInBackend();

  /// The methods this backend can do. Another the server offers is left out, as one the app does not know is.
  Set<SignInMethodKind> get kinds => SignInMethodKind.values.toSet();

  /// What is offered now; null when somebody is signed in already. With null the flow stays on "Signed in." until the app takes
  /// the page away.
  ///
  /// A server that answers but offers nothing now is a thrown [SignInDenied] or [SignInHeld]: the flow shows its reason with a
  /// retry, for a [SignInHeld] once its seconds have passed. Anything else thrown reads as a server that cannot be reached.
  ///
  /// A backend that keeps something when a sign-in is done answers neither this nor a step until that has ended: the flow asks
  /// again when the step's time is up, which it cannot tell from a sign-in that is being kept.
  Future<SignInOffer?> offer();

  /// [account] is empty on a later step whose account nobody typed: the server knows whose sign-in waits.
  Future<SignInAnswer> password(String account, String password) async =>
      const SignInDenied('not_offered');

  /// A one-time code, or a recovery code when [recovery]. It belongs to the sign-in that waits: no account is given.
  Future<SignInAnswer> code(String code, {required bool recovery}) async =>
      const SignInDenied('not_offered');

  Future<SignInAnswer> certificate() async => const SignInDenied('not_offered');

  /// The one secret of a [SignInMethodKind.accessKey].
  Future<SignInAnswer> accessKey(String key) async =>
      const SignInDenied('not_offered');

  /// The name of a [SignInMethodKind.account], with no secret.
  Future<SignInAnswer> account(String account) async =>
      const SignInDenied('not_offered');

  /// "Continue as who your organisation says".
  Future<SignInAnswer> proxy() async => const SignInDenied('not_offered');

  /// Signs in with the computer's own Kerberos ticket: a `negotiate` the server offers. No account is given. A refusal the
  /// client works out itself is `no_ticket` (none to send), `ticket_not_sent` (a browser sent none), `ticket_refused` or
  /// `server_unproven`; each has words in [SignInStrings.refusal].
  Future<SignInAnswer> negotiate() async => const SignInDenied('not_offered');

  /// Asks its server for a challenge, then [authenticator], then posts the assertion: any step may be refused.
  Future<SignInAnswer> passkey(PasskeyAuthenticator authenticator) async =>
      const SignInDenied('not_offered');

  /// The person asked to start again: drop the sign-in that waits.
  Future<void> startAgain() async {}

  /// [SignInFlow] stopped waiting for a call that is still out: the step's time is up, or the flow has another backend or is
  /// gone. The flow ignores the answer; a backend that does something with one, such as keeping a session, does not for that call.
  ///
  /// A backend serves one flow at a time, so every call still out is that flow's.
  void abandon() {}
}
