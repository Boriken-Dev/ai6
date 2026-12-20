import 'dart:async';

import 'package:caney/sign_in.dart';
import 'package:flutter/services.dart' show TextInput;
import 'package:material_ui/material_ui.dart';

import '../access/passkey_credentials.dart';
import '../main.dart';
import '../theme/oo_backdrop.dart';
import '../theme/oo_tokens.dart';

/// The first page of a board with no sign-in: caney's [SignInScreen] over the methods the gateway
/// accepts, with the wallpaper behind it. Each method's callback goes only to the [MissionBoard]'s
/// own sign-in, which keeps what the gateway answered; nothing typed is kept here.
class SignInPage extends StatefulWidget {
  const SignInPage({required this.board, super.key});

  final MissionBoard board;

  /// The widest the panel gets.
  static const panelWidth = 420.0;

  @override
  State<SignInPage> createState() => _SignInPageState();
}

class _SignInPageState extends State<SignInPage> {
  /// What the gateway accepts; the password form until it says otherwise.
  SignInMethods _methods = SignInMethods.unknown;

  /// Bumped by Start again: the screen is built anew, at the first step.
  int _attempt = 0;

  /// Why the last sign-in or run ended, which the screen cannot be told; said until the person
  /// tries again.
  String? _reason;

  /// Whether a callback is running.
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    _reason = widget.board.loginError;
    unawaited(_prepare());
  }

  /// Runs once before anyone types: the methods the gateway names.
  Future<void> _prepare() async {
    final methods = await widget.board.loadSignInMethods();
    if (mounted) setState(() => _methods = methods);
  }

  bool get _waiting => widget.board.pendingSignIn != null;

  /// Whether a passkey may be asked for here: the gateway offers it and this build has WebAuthn.
  bool get _passkeyHere =>
      _methods.passkey && widget.board.passkeyCredentials.available;

  /// Runs a method's call on the board, then says what became of it.
  Future<SignInResult> _try(
    Future<void> Function() call, {
    required bool first,
    String? account,
  }) async {
    setState(() {
      _reason = null;
      _busy = true;
    });
    try {
      await call();
    } finally {
      if (mounted) setState(() => _busy = false);
    }
    return _outcome(first: first, account: account);
  }

  /// The board's state after a call, as the screen takes it. [first] is the call that may end in
  /// a further step; a call made in one cannot.
  SignInResult _outcome({required bool first, String? account}) {
    final board = widget.board;
    if (board.accessToken != null) {
      // Tells the browser and password managers the sign-in went through, so they offer to keep
      // the account and password; the page may be gone before the screen can say so.
      TextInput.finishAutofillContext();
      return const SignedIn();
    }
    if (first && board.pendingSignIn != null) {
      return SignInNextStep(_nextMethods(), account: account);
    }
    if (board.loginWait case final wait?) {
      final seconds = wait.inSeconds + (wait.inMilliseconds % 1000 > 0 ? 1 : 0);
      return SignInWait(seconds);
    }
    return SignInRefused(board.loginError ?? _strings.failed);
  }

  /// What the waiting sign-in may be given next: a code from the authenticator app, a recovery
  /// code, a passkey.
  List<SignInMethod> _nextMethods() {
    final pending = widget.board.pendingMethods;
    final byCode =
        !pending.contains('passkey') ||
        pending.contains('totp') ||
        pending.contains('recovery_code');
    return [
      if (byCode) SignInMethod(SignInMethodKind.totp, _strings.code),
      if (pending.contains('recovery_code'))
        SignInMethod(SignInMethodKind.recoveryCode, _strings.recoveryCode),
      if (pending.contains('passkey') && (_passkeyHere || !byCode))
        const SignInMethod(SignInMethodKind.passkey, 'Passkey'),
    ];
  }

  /// What the gateway accepts at the first step.
  List<SignInMethod> get _firstMethods => [
    if (_methods.password)
      SignInMethod(SignInMethodKind.password, _strings.password),
    if (_methods.proxy)
      const SignInMethod(SignInMethodKind.certificate, 'Organization'),
    // A desktop build lists a passkey only when nothing else signs in, to say why it cannot.
    if (_methods.passkey &&
        (_passkeyHere || (!_methods.password && !_methods.proxy)))
      const SignInMethod(SignInMethodKind.passkey, 'Passkey'),
  ];

  SignInStrings get _strings => SignInStrings(
    title: _methods.password
        ? 'Use your directory account or an AI6 access key.'
        : 'Sign in',
    submit: 'Continue',
    waitMessage: 'Too many sign-in tries.',
    certificateNote:
        'Continue with the account authenticated by your organization.',
    certificateRetry: 'Continue with organization sign-in',
    passkeyButton: _waiting ? 'Use a passkey' : 'Sign in with a passkey',
    passkeyUnavailable: _waiting
        ? 'This sign-in needs a passkey, which only a browser can use. '
              'Start again in a browser.'
        : 'This gateway signs in with a passkey, which only a browser can '
              'use. Open Outer Office in a browser.',
  );

  SignInCallbacks get _callbacks {
    final board = widget.board;
    return SignInCallbacks(
      password: (account, secret) => _try(
        () => board.login(account.trim(), secret),
        first: true,
        account: account.trim(),
      ),
      totp: (account, code) => _try(
        () => board.loginCode(code.trim()),
        first: false,
        account: account,
      ),
      recoveryCode: (account, code) => _try(
        () => board.loginCode(code.trim(), recovery: true),
        first: false,
        account: account,
      ),
      certificate: (account) =>
          _try(board.loginViaProxy, first: true, account: account),
      passkey: (account, _) =>
          _try(board.loginPasskey, first: account == null, account: account),
    );
  }

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final wallpaper = tokens.decorated ? tokens.backdrop : null;
    final methods = _firstMethods;
    final background = signInBackground(tokens);
    final body = methods.isEmpty
        ? _Notice(
            'This gateway has no sign-in set up. An administrator can configure one.',
            background: background,
          )
        : SignInScreen(
            key: ValueKey(_attempt),
            methods: methods,
            callbacks: _callbacks,
            brand: SignInBrand(name: 'Outer Office', accent: tokens.accent),
            background: background,
            strings: _strings,
            passkeys: _BoardPasskeys(widget.board.passkeyCredentials),
          );
    final reason = _reason;
    return Stack(
      fit: StackFit.expand,
      children: [
        body,
        if (wallpaper != null)
          Positioned.fill(
            child: IgnorePointer(
              child: LayoutBuilder(
                builder: (context, box) =>
                    OoBackdrop.label(
                      box.biggest,
                      SignInPage.panelWidth,
                      wallpaper,
                    ) ??
                    const SizedBox.shrink(),
              ),
            ),
          ),
        if (reason != null)
          Align(
            alignment: Alignment.topCenter,
            child: SafeArea(
              child: Padding(
                padding: const EdgeInsets.all(16),
                child: _Banner(
                  tokens: tokens,
                  child: Semantics(
                    liveRegion: true,
                    child: Text(
                      reason,
                      key: const ValueKey('sign-in-error'),
                      textAlign: TextAlign.center,
                      style: TextStyle(color: tokens.danger),
                    ),
                  ),
                ),
              ),
            ),
          ),
        if (_waiting)
          Align(
            alignment: Alignment.bottomCenter,
            child: SafeArea(
              child: Padding(
                padding: const EdgeInsets.all(16),
                child: _Banner(
                  tokens: tokens,
                  child: TextButton(
                    key: const ValueKey('sign-in-start-again'),
                    onPressed: _busy
                        ? null
                        : () {
                            widget.board.cancelPendingSignIn();
                            setState(() {
                              _attempt++;
                              _reason = null;
                            });
                          },
                    child: const Text('Start again'),
                  ),
                ),
              ),
            ),
          ),
      ],
    );
  }
}

/// A line of text on a panel over the screen's own background.
class _Banner extends StatelessWidget {
  const _Banner({required this.tokens, required this.child});

  final OoTokens tokens;
  final Widget child;

  @override
  Widget build(BuildContext context) => ConstrainedBox(
    constraints: const BoxConstraints(maxWidth: SignInPage.panelWidth),
    child: Material(
      color: tokens.surface,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(12),
        side: BorderSide(color: tokens.border),
      ),
      child: Padding(padding: const EdgeInsets.all(12), child: child),
    ),
  );
}

/// What the page says when the gateway offers nothing to sign in with.
class _Notice extends StatelessWidget {
  const _Notice(this.text, {required this.background});

  final String text;
  final SignInBackground? background;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final opacity = background == null
        ? 1.0
        : panelOpacityFor(
            surface: scheme.surface,
            text: scheme.onSurface,
            opacity: background!.panelOpacity,
          );
    return Material(
      color: scheme.surface,
      child: SignInBackdrop(
        background: background ?? const SignInBackground(scrim: 0),
        brightness: scheme.brightness,
        base: scheme.surfaceContainerLow,
        child: SafeArea(
          child: Center(
            child: SingleChildScrollView(
              padding: const EdgeInsets.all(16),
              child: ConstrainedBox(
                constraints: const BoxConstraints(
                  maxWidth: SignInPage.panelWidth,
                ),
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    color: scheme.surface.withValues(alpha: opacity),
                    borderRadius: BorderRadius.circular(12),
                    border: Border.all(color: scheme.outlineVariant),
                  ),
                  child: Padding(
                    padding: const EdgeInsets.all(24),
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Semantics(
                          header: true,
                          child: Text(
                            'Outer Office',
                            textAlign: TextAlign.center,
                            style: theme.textTheme.headlineSmall,
                          ),
                        ),
                        const SizedBox(height: 16),
                        Text(
                          text,
                          key: const ValueKey('sign-in-help'),
                          textAlign: TextAlign.center,
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// The screen's view of the board's own WebAuthn. The gateway's options and the device's answer
/// are WebAuthn's JSON and pass through the board as text, so the screen is only told whether a
/// passkey can be asked for here; the board asks.
class _BoardPasskeys implements PasskeyAuthenticator {
  const _BoardPasskeys(this._credentials);

  final PasskeyCredentials _credentials;

  @override
  bool get available => _credentials.available;

  @override
  Future<PasskeyAssertion> get(PasskeyRequest request) =>
      throw UnsupportedError('The board asks the device for a passkey.');
}

/// The theme's wallpaper as the sign-in screen's background: the drawing, its sentinel colours
/// mapped to the wallpaper's, behind a panel at [ooArtPanelOpacity]; null when the theme has no
/// wallpaper, it is turned off, or high contrast is on.
SignInBackground? signInBackground(OoTokens tokens) {
  final wallpaper = tokens.decorated ? tokens.backdrop : null;
  if (wallpaper == null) return null;
  return SignInBackground.svgAsset(
    ooWallpaperAsset,
    colours: {
      for (final colour in ooWallpaperColours(wallpaper).entries)
        colour.key: (_) => colour.value,
    },
    scrim: 0,
    panelOpacity: ooArtPanelOpacity,
  );
}
