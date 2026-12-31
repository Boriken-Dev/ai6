import 'dart:async';

import 'package:flutter/widgets.dart';

import 'passkey.dart';

/// The ways a person can prove who they are, by the id a server names them with.
enum SignInMethodKind {
  password('password'),
  certificate('certificate'),
  totp('totp'),
  recoveryCode('recovery_code'),
  passkey('passkey'),
  proxy('proxy'),

  /// The computer's own Kerberos ticket: nothing is entered, as with [proxy].
  negotiate('negotiate'),

  /// One secret and nothing else: an access key, a token.
  accessKey('access_key'),

  /// A name and no secret.
  account('account');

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

/// Where the sign-in is: asking who and how ([first]), or a proof already accepted and a further one wanted ([next]).
@immutable
class SignInStep {
  /// Nothing known yet: the screen asks for the account where the method needs one.
  const SignInStep.first() : account = null, isNext = false;

  /// [account] is already named, as after a password: the screen shows it and does not ask again. Empty: the server knows
  /// whose sign-in waits, so it is neither shown nor asked. Null: nobody named it, so a password (or a name alone) asks for
  /// it. A code never asks on a next step: it belongs to the sign-in that waits.
  const SignInStep.next({required this.account}) : isNext = true;

  final String? account;

  final bool isNext;

  @override
  bool operator ==(Object other) =>
      other is SignInStep && other.account == account && other.isNext == isNext;

  @override
  int get hashCode => Object.hash(account, isNext);
}

/// A further field of the app's on the first step, below the method's own: what this device is called.
@immutable
class SignInField {
  const SignInField({
    required this.id,
    required this.label,
    required this.onChanged,
    this.value = '',
    this.optional = false,
    this.autofillHints = const [],
  });

  /// Its own among the fields: what keeps what was typed as the fields are given again.
  final String id;
  final String label;

  /// What the field holds at first. A new one takes its place while the person has not typed.
  final String value;

  /// Whether it may be left empty; else the button is off while it is.
  final bool optional;

  /// What a password manager is told of it; none, and it is told nothing.
  final List<String> autofillHints;

  /// Told what the field holds each time that changes. Read it where the method's callback is answered.
  final ValueChanged<String> onChanged;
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
/// [account] names the account when the callback knows it more exactly than what was typed. Null: the one typed for the method
/// just tried, and where none was, the next step's password asks for it. Empty: the server knows whose sign-in waits, so it is
/// neither shown nor asked.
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
    this.proxy,
    this.negotiate,
    this.accessKey,
    this.account,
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

  /// The person asked to continue as the account their organisation's proxy vouches for: nothing is entered. `account` is the
  /// step's account, if one is named.
  final FutureOr<SignInResult> Function(String? account)? proxy;

  /// The person asked to continue with the computer's own ticket: nothing is entered. `account` is the step's account, if one
  /// is named.
  final FutureOr<SignInResult> Function(String? account)? negotiate;

  /// `(account, key)`: the step's account, if one is named, and the one secret asked for.
  final FutureOr<SignInResult> Function(String? account, String key)? accessKey;

  /// The name alone: no secret is asked.
  final FutureOr<SignInResult> Function(String account)? account;

  bool offers(SignInMethodKind kind) => switch (kind) {
    SignInMethodKind.password => password != null,
    SignInMethodKind.totp => totp != null,
    SignInMethodKind.recoveryCode => recoveryCode != null,
    SignInMethodKind.certificate => certificate != null,
    SignInMethodKind.passkey => passkey != null,
    SignInMethodKind.proxy => proxy != null,
    SignInMethodKind.negotiate => negotiate != null,
    SignInMethodKind.accessKey => accessKey != null,
    SignInMethodKind.account => account != null,
  };
}

/// Every text the screen and the flow show, English by default; an app passes its own translation.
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
    this.waitOver = 'You can try again.',
    this.failed = 'Sign in failed. Try again.',
    this.certificateNote = 'This connection is signed in with a certificate your browser or system chooses when it connects.',
    this.certificateButton = 'Use the certificate',
    this.certificateRetry = 'Try again',
    this.passkeyButton = 'Use a passkey',
    this.passkeyUnavailable = 'Passkeys are not available in this app yet.',
    this.passkeyCancelled = 'The passkey was not used.',
    this.passkeySite = 'A passkey cannot be used with this server\'s address.',
    this.showPassword = 'Show password',
    this.hidePassword = 'Hide password',
    this.startAgain = 'Start again',
    this.proxyNote = 'Continue as the account your organisation says you are.',
    this.proxyButton = 'Continue with your organisation',
    this.negotiateNote =
        'Continue with the account you are signed in to this computer with.',
    this.negotiateButton = 'Use this computer\'s account',
    this.certificateMethod = 'Certificate',
    this.proxyMethod = 'Organisation',
    this.negotiateMethod = 'This computer',
    this.passkeyMethod = 'Passkey',
    this.loading = 'Loading',
    this.unreachable = 'Cannot reach the server.',
    this.retry = 'Try again',
    this.nothingSetUp = 'No way to sign in is set up here.',
    this.notUsable =
        'This app cannot use the way of signing in that the server asks for.',
    this.timeUp = 'The time to finish signing in ran out. Start again.',
    this.setupAllowed =
        'This account needs a code set up before it can sign in.',
    this.setupAction = 'Set one up',
    this.setupAdministrator =
        'This account needs a code set up. Ask an administrator.',
    this.unknownReason = 'Sign in was refused.',
    this.continuing = 'Continuing your sign-in',
    this.certificateMissing = 'This connection did not present a certificate.',
    this.accessKey = 'Access key',
    this.accountMethod = 'Name only',
    this.showAccessKey = 'Show key',
    this.hideAccessKey = 'Hide key',
    this.signOutHeading = 'Sign out',
    this.signingOut = 'Signing out',
    this.signedOut = 'Signed out.',
    this.signOutFailed =
        'The sign-out could not be confirmed. You may still be signed in.',
    this.refusal = _refusal,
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

  /// Said once when a wait is over.
  final String waitOver;

  final String failed;
  final String certificateNote;

  /// The button of a [SignInMethodKind.certificate] panel, before a try and once one was refused or none was sent.
  final String certificateButton;
  final String certificateRetry;
  final String passkeyButton;
  final String passkeyUnavailable;
  final String passkeyCancelled;

  /// For a [PasskeySiteRefused].
  final String passkeySite;
  final String showPassword;
  final String hidePassword;
  final String startAgain;

  /// The note of a [SignInMethodKind.proxy] panel, and its button.
  final String proxyNote;
  final String proxyButton;

  /// The note of a [SignInMethodKind.negotiate] panel, and its button.
  final String negotiateNote;
  final String negotiateButton;

  /// What a tab or picker entry says when the app gives no label for the method.
  final String certificateMethod;
  final String proxyMethod;
  final String negotiateMethod;
  final String passkeyMethod;

  /// [SignInFlow]'s loading panel, its "cannot reach the server" panel and the button that asks again.
  final String loading;
  final String unreachable;
  final String retry;

  /// The panel for an offer with no method, and for one whose methods this app does not know.
  final String nothingSetUp;
  final String notUsable;

  /// The notice when the time of a waiting sign-in is up and the flow went back to the start.
  final String timeUp;

  /// The notices about a factor the person has not set up, and the button of the first.
  final String setupAllowed;
  final String setupAction;
  final String setupAdministrator;

  /// The words for a refusal reason nothing else names.
  final String unknownReason;

  /// Under the heading of a later step whose account the flow does not know.
  final String continuing;

  /// Why a certificate is shown that the request did not carry.
  final String certificateMissing;

  /// The field of a [SignInMethodKind.accessKey], its tab where the app labels none, and the button that reveals it.
  final String accessKey;
  final String showAccessKey;
  final String hideAccessKey;

  /// What the tab of a [SignInMethodKind.account] says when the app gives no label.
  final String accountMethod;

  /// [SignOutFlow]'s heading, what it says while it asks and once it went through, and where that is not known.
  final String signOutHeading;
  final String signingOut;
  final String signedOut;
  final String signOutFailed;

  /// The words for a refusal reason (`failed`, `ended`, `not_offered`, `too_many_attempts`, `unavailable`, `unreadable`,
  /// `no_certificate`, `certificate_expired`, `certificate_not_enrolled`, `disabled`, and of the ticket `no_ticket`,
  /// `ticket_not_sent`, `ticket_refused`, `server_unproven`) of the method just tried; null for a
  /// reason it does not know, which [unknownReason] then says.
  final String? Function(String reason, SignInMethodKind? method) refusal;

  SignInStrings copyWith({
    String? password,
    String? certificateButton,
    String? accessKey,
    String? loading,
    String? Function(String reason, SignInMethodKind? method)? refusal,
    String Function(String account)? signingInAs,
  }) => SignInStrings(
    heading: heading,
    account: account,
    password: password ?? this.password,
    code: code,
    recoveryCode: recoveryCode,
    submit: submit,
    working: working,
    signedIn: signedIn,
    signingInAs: signingInAs ?? this.signingInAs,
    chooseMethod: chooseMethod,
    waitMessage: waitMessage,
    waitCountdown: waitCountdown,
    waitOver: waitOver,
    failed: failed,
    certificateNote: certificateNote,
    certificateButton: certificateButton ?? this.certificateButton,
    certificateRetry: certificateRetry,
    passkeyButton: passkeyButton,
    passkeyUnavailable: passkeyUnavailable,
    passkeyCancelled: passkeyCancelled,
    passkeySite: passkeySite,
    showPassword: showPassword,
    hidePassword: hidePassword,
    startAgain: startAgain,
    proxyNote: proxyNote,
    proxyButton: proxyButton,
    negotiateNote: negotiateNote,
    negotiateButton: negotiateButton,
    certificateMethod: certificateMethod,
    proxyMethod: proxyMethod,
    negotiateMethod: negotiateMethod,
    passkeyMethod: passkeyMethod,
    loading: loading ?? this.loading,
    unreachable: unreachable,
    retry: retry,
    nothingSetUp: nothingSetUp,
    notUsable: notUsable,
    timeUp: timeUp,
    setupAllowed: setupAllowed,
    setupAction: setupAction,
    setupAdministrator: setupAdministrator,
    unknownReason: unknownReason,
    continuing: continuing,
    certificateMissing: certificateMissing,
    accessKey: accessKey ?? this.accessKey,
    accountMethod: accountMethod,
    showAccessKey: showAccessKey,
    hideAccessKey: hideAccessKey,
    signOutHeading: signOutHeading,
    signingOut: signingOut,
    signedOut: signedOut,
    signOutFailed: signOutFailed,
    refusal: refusal ?? this.refusal,
  );

  static String _signingInAs(String account) =>
      account.isEmpty ? 'Continuing your sign-in' : 'Signing in as $account';

  static String _waitCountdown(int seconds) => seconds == 1
      ? 'Try again in 1 second.'
      : 'Try again in $seconds seconds.';

  static String? _refusal(
    String reason,
    SignInMethodKind? method,
  ) => switch (reason) {
    'failed' => switch (method) {
      SignInMethodKind.password => 'The account or password was not accepted.',
      SignInMethodKind.totp => 'That code was not accepted.',
      SignInMethodKind.recoveryCode => 'That recovery code was not accepted.',
      SignInMethodKind.passkey => 'That passkey was not accepted.',
      SignInMethodKind.certificate => 'That certificate was not accepted.',
      SignInMethodKind.proxy =>
        'Your organisation\'s sign-in was not accepted.',
      SignInMethodKind.negotiate =>
        'This computer\'s account was not accepted.',
      SignInMethodKind.accessKey => 'That key was not accepted.',
      SignInMethodKind.account => 'That account was not accepted.',
      null => 'Sign in failed. Try again.',
    },
    'ended' => 'This sign in has ended. Start again.',
    'not_offered' => 'This way of signing in is not offered here.',
    'too_many_attempts' => 'Too many attempts.',
    'unavailable' => 'Sign in is not available right now. Try again.',
    'unreadable' => 'The server\'s answer could not be read.',
    'no_certificate' => 'No certificate was presented.',
    'certificate_expired' => 'The certificate has expired.',
    'certificate_not_enrolled' =>
      'This certificate is not set up for any account.',
    'disabled' => 'This account is disabled. Ask an administrator.',
    'no_ticket' => 'This computer has no ticket to sign in with. Check that you are signed in to your organisation\'s domain and can reach it, or sign in another way.',
    'ticket_not_sent' => 'This browser did not send this computer\'s account: it does so only for addresses it is told to trust. Sign in another way, or ask an administrator to allow this address.',
    'ticket_refused' => 'The server did not accept this computer\'s account. Sign in another way, or ask an administrator.',
    'server_unproven' => 'The server did not prove who it is, so the sign-in was dropped. Ask an administrator.',
    _ => null,
  };
}
