import 'dart:async';

import 'package:flutter/widgets.dart';

import 'passkey.dart';

/// The ways a person can prove who they are, by the id a server names them with.
enum SignInMethodKind {
  password('password'),
  certificate('certificate'),
  totp('totp'),
  recoveryCode('recovery_code'),
  passkey('passkey');

  const SignInMethodKind(this.id);

  /// The id a server uses.
  final String id;

  /// The kind [id] names, or null for an id this screen has no form for.
  static SignInMethodKind? fromId(String id) {
    for (final kind in values) {
      if (kind.id == id) return kind;
    }
    return null;
  }
}

/// One way offered, with the label its tab or picker entry shows.
@immutable
class SignInMethod {
  const SignInMethod(this.kind, this.label);

  final SignInMethodKind kind;
  final String label;

  @override
  bool operator ==(Object other) =>
      other is SignInMethod && other.kind == kind && other.label == label;

  @override
  int get hashCode => Object.hash(kind, label);
}

/// Where the sign-in is: asking who and how ([first]), or the account already named and a further proof wanted ([next]).
@immutable
class SignInStep {
  /// Nothing known yet: the screen asks for the account where the method needs one.
  const SignInStep.first() : account = null;

  /// [account] is already named, as after a password: the screen shows it and does not ask again.
  const SignInStep.next({required String this.account});

  final String? account;

  bool get isNext => account != null;

  @override
  bool operator ==(Object other) =>
      other is SignInStep && other.account == account;

  @override
  int get hashCode => account.hashCode;
}

/// The name, mark and colour of the product being signed in to.
@immutable
class SignInBrand {
  const SignInBrand({
    required this.name,
    this.mark,
    this.wordmark,
    this.accent,
  });

  /// Shown as text under the mark, and the accessible label of [wordmark] when there is one.
  final String name;

  /// Drawn above the name, 56 logical pixels high.
  final ImageProvider? mark;

  /// The brand's wordmark or logo, drawn under [mark] in place of the visible [name] text; screen readers still read [name].
  final Widget? wordmark;

  /// The colour of the buttons and the selected tab; the surrounding theme's primary when null.
  final Color? accent;
}

/// What a callback answers, and the screen shows.
sealed class SignInResult {
  const SignInResult();
}

/// Signed in: the screen finishes the platform's autofill context and calls [SignInScreen.onSignedIn].
final class SignedIn extends SignInResult {
  const SignedIn();
}

/// A button inside a notice, for what the person can do about it (for example "Set up a code"); the app handles it.
@immutable
final class SignInNoticeAction {
  const SignInNoticeAction({required this.label, required this.onPressed});

  final String label;
  final VoidCallback onPressed;

  /// Equal by [label] alone: a new closure on every rebuild is the same action.
  @override
  bool operator ==(Object other) =>
      other is SignInNoticeAction && other.label == label;

  @override
  int get hashCode => label.hashCode;
}

/// A message above the sign-in button, with an optional [action]; an [error] is drawn as one, otherwise as information.
@immutable
final class SignInNotice {
  const SignInNotice({required this.message, this.action, this.error = true});

  final String message;
  final SignInNoticeAction? action;
  final bool error;

  @override
  bool operator ==(Object other) =>
      other is SignInNotice &&
      other.message == message &&
      other.action == action &&
      other.error == error;

  @override
  int get hashCode => Object.hash(message, action, error);
}

/// Not signed in; [message] is shown, with [action] when given, and the person may try again.
final class SignInRefused extends SignInResult {
  const SignInRefused(this.message, {this.action});

  final String message;
  final SignInNoticeAction? action;
}

/// Not now: the screen counts [seconds] down and takes no attempt until it is zero.
final class SignInWait extends SignInResult {
  const SignInWait(this.seconds, {this.message});

  final int seconds;

  /// Shown above the count; the screen's own text when null.
  final String? message;
}

/// The first proof was accepted and another is wanted: the screen goes to [SignInStep.next] with [methods] to choose from.
/// [account] names the account when the callback knows it more exactly than what was typed.
final class SignInNextStep extends SignInResult {
  const SignInNextStep(this.methods, {this.account});

  final List<SignInMethod> methods;
  final String? account;
}

typedef AccountSecret = FutureOr<SignInResult> Function(
  String account,
  String secret,
);

/// One callback per method. The screen calls the one of the selected method with what the person entered and shows the result.
@immutable
class SignInCallbacks {
  const SignInCallbacks({
    this.password,
    this.totp,
    this.recoveryCode,
    this.certificate,
    this.passkey,
    this.startAgain,
  });

  /// The person pressed "start again" on a [SignInStep.next] step. The screen goes back to its first step with the methods it was
  /// given; an app that started the screen on a next step shows its own first step in answer. The action is shown only when set.
  final VoidCallback? startAgain;

  /// `(account, password)`.
  final AccountSecret? password;

  /// `(account, one-time code)`.
  final AccountSecret? totp;

  /// `(account, recovery code)`.
  final AccountSecret? recoveryCode;

  /// The person asked to try again: the connection's certificate is the browser's or the system's to choose, so nothing is
  /// entered. `account` is the step's account, if one is named.
  final FutureOr<SignInResult> Function(String? account)? certificate;

  /// The person pressed the passkey button. The callback fetches its challenge, asks [authenticator] for the assertion
  /// (`authenticator.get`) and sends it. Only called when [PasskeyAuthenticator.available].
  final FutureOr<SignInResult> Function(
    String? account,
    PasskeyAuthenticator authenticator,
  )?
  passkey;

  bool offers(SignInMethodKind kind) => switch (kind) {
    SignInMethodKind.password => password != null,
    SignInMethodKind.totp => totp != null,
    SignInMethodKind.recoveryCode => recoveryCode != null,
    SignInMethodKind.certificate => certificate != null,
    SignInMethodKind.passkey => passkey != null,
  };
}

/// Every text the screen itself shows, English by default; an app passes its own translation.
@immutable
class SignInStrings {
  const SignInStrings({
    this.heading = 'Sign in',
    this.account = 'Account',
    this.password = 'Password',
    this.code = 'Code',
    this.recoveryCode = 'Recovery code',
    this.submit = 'Sign in',
    this.working = 'Signing in',
    this.signedIn = 'Signed in.',
    this.signingInAs = _signingInAs,
    this.chooseMethod = 'Sign in with',
    this.waitMessage = 'Too many attempts.',
    this.waitCountdown = _waitCountdown,
    this.failed = 'Sign in failed. Try again.',
    this.certificateNote = 'This connection is signed in with a certificate your browser or system chooses when it connects.',
    this.certificateRetry = 'Try again',
    this.passkeyButton = 'Use a passkey',
    this.passkeyUnavailable = 'Passkeys are not available in this app yet.',
    this.passkeyCancelled = 'The passkey was not used.',
    this.showPassword = 'Show password',
    this.hidePassword = 'Hide password',
    this.startAgain = 'Start again',
  });

  /// The heading of the panel, under the brand.
  final String heading;
  final String account;
  final String password;
  final String code;
  final String recoveryCode;
  final String submit;
  final String working;
  final String signedIn;
  final String Function(String account) signingInAs;
  final String chooseMethod;
  final String waitMessage;
  final String Function(int seconds) waitCountdown;
  final String failed;
  final String certificateNote;
  final String certificateRetry;
  final String passkeyButton;
  final String passkeyUnavailable;
  final String passkeyCancelled;
  final String showPassword;
  final String hidePassword;
  final String startAgain;

  static String _signingInAs(String account) => 'Signing in as $account';

  static String _waitCountdown(int seconds) => seconds == 1
      ? 'Try again in 1 second.'
      : 'Try again in $seconds seconds.';
}
