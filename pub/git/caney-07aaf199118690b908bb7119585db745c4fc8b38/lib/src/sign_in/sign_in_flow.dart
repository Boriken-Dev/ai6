import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import 'backend.dart';
import 'background.dart';
import 'chrome.dart';
import 'countdown.dart';
import 'model.dart';
import 'passkey.dart';
import 'sign_in_screen.dart';

/// Thrown to the screen for an answer that arrived after what asked for it was gone; the screen is replaced in the next frame.
class _Superseded implements Exception {
  const _Superseded();

  @override
  String toString() => 'The answer came too late.';
}

/// The flow each backend serves: the newest to begin with it.
final _serving = Expando<_SignInFlowState>();

enum _Mode {
  loading,
  unreachable,
  refused,
  nothingSetUp,
  notUsable,
  signedIn,
  screen,
  ended,
}

/// The sign-in from the first question to the end, over a [SignInBackend]: the app's half of [SignInScreen].
///
/// It loads the offer, shows loading, unreachable and nothing-to-use panels, maps the offer's method ids to tabs, follows a later
/// step (and a page loaded in the middle of one), turns refusals into words, and ends with `TextInput.finishAutofillContext`
/// and [onSignedIn]. It keeps no password, code or token, and logs none.
///
/// A backend serves one flow, the newest: one that begins ends the one before, which gives up its calls and says that its
/// sign-in has ended.
class SignInFlow extends StatefulWidget {
  const SignInFlow({
    required this.backend,
    required this.brand,
    required this.onSignedIn,
    this.strings = const SignInStrings(),
    this.background,
    this.reasonText,
    this.labels = const {},
    this.onSetUp,
    this.notice,
    this.passkeys,
    this.accountHints = const [AutofillHints.username],
    this.fields = const [],
    this.frame,
    super.key,
  });

  /// The product's calls. A new backend begins again with its offer.
  final SignInBackend backend;
  final SignInBrand brand;

  /// Called once a sign-in is done, after the autofill context was finished; also when [SignInBackend.offer] answers null,
  /// without it.
  final VoidCallback onSignedIn;
  final SignInStrings strings;
  final SignInBackground? background;

  /// The words for a refusal, given its reason and the method just tried; [SignInStrings.refusal] when null.
  final String Function(String reason, SignInMethodKind? method)? reasonText;

  /// What a tab or picker entry says for a kind, over the words of [strings].
  final Map<SignInMethodKind, String> labels;

  /// The person pressed "set one up" on a step that needs a factor they may set up now. No button when null.
  final VoidCallback? onSetUp;

  /// A notice shown on the first step, for example the reason a refusal gave before the flow was shown.
  final SignInNotice? notice;

  /// The passkey authenticator; [PasskeyAuthenticator.platform] when null.
  final PasskeyAuthenticator? passkeys;

  /// The [AutofillHints] of the account field.
  final List<String> accountHints;

  /// Further fields of the app's on the first step; what was typed in them is kept from one screen to the next.
  final List<SignInField> fields;

  /// Wraps every panel (loading and unreachable included), so an app's own way back is always there.
  final Widget Function(BuildContext context, Widget panel)? frame;

  @override
  State<SignInFlow> createState() => _SignInFlowState();
}

class _SignInFlowState extends State<SignInFlow> {
  _Mode _mode = _Mode.loading;

  /// Bumped whenever answers still on their way must change nothing: a new backend, a start again, a time that is up, a
  /// refused step, the widget going. A continuation acts only if the epoch it began in is the present one.
  int _epoch = 0;

  /// The calls of the present backend still on their way.
  final _out = <Object>{};

  /// This flow has signed somebody in: a newer one ends nothing of it.
  bool _signed = false;

  /// The count of a hold that ended a sign-in, until a screen shows it, and what that screen begins with.
  ({Countdown countdown, String message})? _hold;
  SignInWait? _wait;

  /// Names the screen shown; a new one is a new screen, with nothing typed.
  int _session = 0;

  /// The offer that began the screen shown (its methods) and the latest one (its words and notices).
  SignInOffer? _first;
  SignInOffer? _latest;
  bool _later = false;

  /// The server said that the last certificate asked for was not presented.
  bool _noCertificate = false;
  SignInStep _step = const SignInStep.first();
  SignInNotice? _transient;

  /// No screen has said [_transient] yet.
  bool _unsaid = false;
  Timer? _ends;

  /// Why there is no offer, in words, and the seconds until the person may ask again.
  String _refusal = '';
  int _held = 0;
  int _heldSeconds = 0;
  Timer? _holds;

  /// What the person typed in each of the app's fields.
  final _typed = <String, String>{};

  List<SignInField> get _fields => [
    for (final field in widget.fields)
      SignInField(
        id: field.id,
        label: field.label,
        value: _typed[field.id] ?? field.value,
        optional: field.optional,
        autofillHints: field.autofillHints,
        onChanged: (value) {
          _typed[field.id] = value;
          field.onChanged(value);
        },
      ),
  ];

  @override
  void initState() {
    super.initState();
    _open();
  }

  /// Takes the backend and asks it, once this build is done: a flow that this one replaces in it is gone by then, and one
  /// that stays may be told to draw again.
  void _open() {
    final epoch = ++_epoch;
    scheduleMicrotask(() {
      if (!_current(epoch)) return;
      _serve();
      unawaited(_fetch(epoch));
    });
  }

  /// This flow is the backend's one from here on: the one before ends, its calls given up before this one makes any.
  void _serve() {
    final before = _serving[widget.backend];
    _serving[widget.backend] = this;
    if (before != this) before?._end();
  }

  void _end() {
    if (!mounted || _signed) return;
    _ends?.cancel();
    _holds?.cancel();
    _supersede();
    setState(() => _mode = _Mode.ended);
  }

  void _leave(SignInBackend backend) {
    _supersede(backend);
    if (_serving[backend] == this) _serving[backend] = null;
  }

  @override
  void didUpdateWidget(SignInFlow old) {
    super.didUpdateWidget(old);
    if (!identical(old.backend, widget.backend)) {
      _leave(old.backend);
      _ends?.cancel();
      _holds?.cancel();
      _hold = null;
      _noCertificate = false;
      _signed = false;
      _mode = _Mode.loading;
      _transient = null;
      _unsaid = false;
      _open();
    }
  }

  @override
  void dispose() {
    _leave(widget.backend);
    _ends?.cancel();
    _holds?.cancel();
    super.dispose();
  }

  bool _current(int epoch) => mounted && epoch == _epoch;

  /// Answers still on their way change nothing from here on, and their backend is told of them.
  int _supersede([SignInBackend? backend]) {
    if (_out.isNotEmpty) (backend ?? widget.backend).abandon();
    _out.clear();
    return ++_epoch;
  }

  /// [call], counted as on its way until it answers or throws.
  Future<T> _send<T>(Future<T> Function(SignInBackend backend) call) async {
    final mine = Object();
    _out.add(mine);
    try {
      return await call(widget.backend);
    } finally {
      _out.remove(mine);
    }
  }

  PasskeyAuthenticator get _passkeys =>
      widget.passkeys ?? PasskeyAuthenticator.platform;

  /// Back to loading, then the backend's offer. [transient] is a notice for the screen that follows.
  void _restart({SignInNotice? transient}) {
    _ends?.cancel();
    _holds?.cancel();
    final epoch = _supersede();
    setState(() {
      _mode = _Mode.loading;
      _transient = transient;
      _unsaid = transient != null;
    });
    unawaited(_fetch(epoch));
  }

  Future<void> _fetch(int epoch) async {
    final SignInOffer? offer;
    try {
      offer = await _send((backend) => backend.offer());
    } on Object catch (error) {
      if (_current(epoch)) _noOffer(error);
      return;
    }
    if (!_current(epoch)) return;
    if (offer == null) {
      _signed = true;
      setState(() => _mode = _Mode.signedIn);
      widget.onSignedIn();
      return;
    }
    _begin(offer, epoch);
  }

  /// There is no offer: the server refused one ([error] says so), or could not be reached.
  void _noOffer(Object error) {
    setState(() {
      switch (error) {
        case SignInDenied(:final reason):
          _mode = _Mode.refused;
          _refusal = _text(reason, null);
          _held = 0;
        case SignInHeld(:final seconds, :final reason):
          _mode = _Mode.refused;
          _refusal = _text(reason ?? 'too_many_attempts', null);
          _held = seconds > 0 ? seconds : 0;
        default:
          _mode = _Mode.unreachable;
      }
    });
    if (_mode != _Mode.refused || _held == 0) return;
    _heldSeconds = _held;
    final countdown = Countdown(_held);
    _holds = Timer.periodic(const Duration(seconds: 1), (timer) {
      setState(() => _held = countdown.left);
      if (_held == 0) timer.cancel();
    });
  }

  /// Shows a screen for [offer], or the panel that says why there is none.
  void _begin(SignInOffer offer, int epoch) {
    final shape = _shape(offer);
    setState(() {
      if (shape.mode != _Mode.screen) {
        _mode = shape.mode;
        return;
      }
      _mode = _Mode.screen;
      _unsaid = false;
      _session++;
      _first = offer;
      _latest = offer;
      _later = offer.next;
      _wait = switch (_hold) {
        (:final countdown, :final message) when countdown.left > 0 =>
          SignInWait(countdown.left, message: message),
        _ => null,
      };
      _hold = null;
      _step = offer.next
          ? SignInStep.next(account: offer.asksAccount ? null : '')
          : const SignInStep.first();
    });
    _watch(offer, epoch);
  }

  /// Counts the time of a waiting sign-in from now, the moment its offer arrived.
  void _watch(SignInOffer offer, int epoch) {
    _ends?.cancel();
    final ends = offer.endsIn;
    if (!offer.next || ends == null || ends <= Duration.zero) return;
    _ends = Timer(ends, () {
      if (_current(epoch)) {
        _restart(
          transient: SignInNotice(message: widget.strings.timeUp, error: false),
        );
      }
    });
  }

  ({_Mode mode, List<SignInMethod> methods, SignInNotice? why}) _shape(
    SignInOffer offer,
  ) {
    final strings = widget.strings;
    if (offer.methods.isEmpty) {
      return (mode: _Mode.nothingSetUp, methods: const [], why: null);
    }
    final known = <SignInMethodKind>{
      for (final id in offer.methods) ?SignInMethodKind.fromId(id),
    }.where(widget.backend.kinds.contains).toList();
    if (known.isEmpty) {
      return (mode: _Mode.notUsable, methods: const [], why: null);
    }
    bool usable(SignInMethodKind kind) => switch (kind) {
      SignInMethodKind.passkey => _passkeys.available,
      SignInMethodKind.certificate => offer.certificate != false,
      _ => true,
    };
    final usableKinds = known.where(usable).toList();
    // Everything left is something this device cannot do: show it, and the screen says why.
    final kinds = usableKinds.isEmpty ? known : usableKinds;
    final why =
        usableKinds.isEmpty &&
            kinds.contains(SignInMethodKind.certificate) &&
            offer.certificate == false
        ? SignInNotice(message: strings.certificateMissing)
        : null;
    return (
      mode: _Mode.screen,
      methods: [for (final kind in kinds) _method(kind, offer)],
      why: why,
    );
  }

  SignInMethod _method(SignInMethodKind kind, SignInOffer offer) {
    final strings = widget.strings;
    final label =
        (kind == SignInMethodKind.password
            ? offer.passwordTab ?? offer.passwordLabel
            : null) ??
        widget.labels[kind] ??
        switch (kind) {
          SignInMethodKind.password => strings.password,
          SignInMethodKind.totp => strings.code,
          SignInMethodKind.recoveryCode => strings.recoveryCode,
          SignInMethodKind.certificate => strings.certificateMethod,
          SignInMethodKind.proxy => strings.proxyMethod,
          SignInMethodKind.negotiate => strings.negotiateMethod,
          SignInMethodKind.passkey => strings.passkeyMethod,
          SignInMethodKind.accessKey => strings.accessKey,
          SignInMethodKind.account => strings.accountMethod,
        };
    return SignInMethod(kind, label);
  }

  /// The words for the screen of this offer: the password field has the name the offer gives it, and an account the flow does
  /// not know reads as a sign-in continued.
  SignInStrings _stringsFor(SignInOffer offer) {
    final strings = widget.strings;
    return strings.copyWith(
      password:
          offer.passwordLabel ??
          widget.labels[SignInMethodKind.password] ??
          strings.password,
      certificateButton: _noCertificate || offer.certificate == false
          ? strings.certificateRetry
          : null,
      accessKey: widget.labels[SignInMethodKind.accessKey] ?? strings.accessKey,
      signingInAs: (account) =>
          account.isEmpty ? strings.continuing : strings.signingInAs(account),
    );
  }

  SignInNotice? _setupNotice(SignInOffer offer) {
    final strings = widget.strings;
    return switch (offer.setup) {
      SignInSetup.allowed => SignInNotice(
        message: strings.setupAllowed,
        error: false,
        action: widget.onSetUp == null
            ? null
            : SignInNoticeAction(
                label: strings.setupAction,
                onPressed: () => widget.onSetUp?.call(),
              ),
      ),
      SignInSetup.administrator => SignInNotice(
        message: strings.setupAdministrator,
        error: false,
      ),
      null => null,
    };
  }

  String _text(String reason, SignInMethodKind? method) {
    final strings = widget.strings;
    final text =
        widget.reasonText?.call(reason, method) ??
        strings.refusal(reason, method) ??
        (reason == 'unreachable' ? strings.unreachable : strings.unknownReason);
    // A word neither caney nor the app has a sentence for: the developer is told which, and nothing else of the answer.
    if (kDebugMode && text == strings.unknownReason) {
      debugPrint('SignInFlow: no words for the reason "$reason"');
    }
    return text;
  }

  /// [account] is what the screen gave the method: empty or null where it names nobody.
  Future<SignInResult> _call(
    SignInMethodKind method,
    String? account,
    Future<SignInAnswer> Function(SignInBackend backend) call,
  ) async {
    final epoch = _epoch;
    final SignInAnswer answer;
    try {
      answer = await _send(call);
    } on PasskeyCancelled {
      rethrow;
    } on Error {
      // A fault of the program, which says nothing about the server.
      rethrow;
    } on Object {
      if (!_current(epoch)) throw const _Superseded();
      // The person's device may have failed as well as the server.
      if (method == SignInMethodKind.passkey) rethrow;
      return SignInRefused(_text('unreachable', method));
    }
    if (!_current(epoch)) throw const _Superseded();
    return _result(answer, method, account, epoch);
  }

  SignInResult _result(
    SignInAnswer answer,
    SignInMethodKind method,
    String? account,
    int epoch,
  ) {
    switch (answer) {
      case SignInDone():
        // Signed in: the step's time is no longer running.
        _ends?.cancel();
        _signed = true;
        return const SignedIn();
      case SignInMore(:final offer):
        return _more(offer, account, epoch);
      case SignInDenied(:final reason, :final ended):
        final text = _text(reason, method);
        var again = ended;
        if (method == SignInMethodKind.certificate &&
            reason == 'no_certificate') {
          _noCertificate = true;
          // Nothing else to try here: more may be offered by now, on another network for one.
          again |= !_later && _shape(_first!).methods.length == 1;
        }
        // The sign-in is gone: begin again, saying so. Any other refusal leaves the screen as it is.
        if (again) _restart(transient: SignInNotice(message: text));
        return SignInRefused(text);
      case SignInHeld(:final seconds, :final reason, :final ended):
        final text = _text(reason ?? 'too_many_attempts', method);
        if (ended) {
          _hold = seconds > 0
              ? (countdown: Countdown(seconds), message: text)
              : null;
          _restart(transient: SignInNotice(message: text));
        }
        return SignInWait(seconds, message: text);
    }
  }

  SignInResult _more(SignInOffer offer, String? account, int epoch) {
    final shape = _shape(offer);
    if (shape.mode != _Mode.screen) {
      setState(() => _mode = shape.mode);
      _ends?.cancel();
      return SignInRefused(
        shape.mode == _Mode.nothingSetUp
            ? widget.strings.nothingSetUp
            : widget.strings.notUsable,
      );
    }
    if (!offer.next) {
      // A sign-in that begins is a new screen.
      _begin(offer, epoch);
      throw const _Superseded();
    }
    setState(() {
      _latest = offer;
      _later = true;
      _transient = null;
    });
    _watch(offer, epoch);
    // Empty where the server knows whose sign-in waits and nobody named it: nothing is shown or asked.
    return SignInNextStep(
      shape.methods,
      account: offer.asksAccount ? null : account ?? '',
    );
  }

  void _startAgain() {
    _ends?.cancel();
    _holds?.cancel();
    _hold = null;
    final epoch = _supersede();
    final backend = widget.backend;
    setState(() {
      _mode = _Mode.loading;
      _transient = null;
      _unsaid = false;
    });
    unawaited(() async {
      try {
        await backend.startAgain();
      } on Object catch (error) {
        if (_current(epoch)) _noOffer(error);
        return;
      }
      if (_current(epoch)) await _fetch(epoch);
    }());
  }

  /// "Start again" on a flow that a newer one ended: it is the newest from here on.
  void _takeBack() {
    _serve();
    _startAgain();
  }

  void _retry() {
    if (_mode == _Mode.loading) return;
    // A reason that no screen has said yet waits for the next one.
    _restart(transient: _unsaid ? _transient : null);
  }

  SignInCallbacks get _callbacks => SignInCallbacks(
    password: (account, secret) => _call(
      SignInMethodKind.password,
      account,
      (b) => b.password(account, secret),
    ),
    totp: (account, code) => _call(
      SignInMethodKind.totp,
      account,
      (b) => b.code(code, recovery: false),
    ),
    recoveryCode: (account, code) => _call(
      SignInMethodKind.recoveryCode,
      account,
      (b) => b.code(code, recovery: true),
    ),
    certificate: (account) =>
        _call(SignInMethodKind.certificate, account, (b) => b.certificate()),
    proxy: (account) =>
        _call(SignInMethodKind.proxy, account, (b) => b.proxy()),
    negotiate: (account) =>
        _call(SignInMethodKind.negotiate, account, (b) => b.negotiate()),
    accessKey: (account, key) =>
        _call(SignInMethodKind.accessKey, account, (b) => b.accessKey(key)),
    account: (account) =>
        _call(SignInMethodKind.account, account, (b) => b.account(account)),
    passkey: (account, authenticator) => _call(
      SignInMethodKind.passkey,
      account,
      (b) => b.passkey(authenticator),
    ),
    startAgain: _startAgain,
  );

  /// The screen, with words and notices made from the offers as they are now, so new strings reach it.
  Widget _screen() {
    final first = _first!;
    final latest = _latest!;
    return SignInScreen(
      key: ValueKey('flow-screen-$_session'),
      methods: _shape(first).methods,
      step: _step,
      callbacks: _callbacks,
      brand: widget.brand,
      background: widget.background,
      strings: _stringsFor(latest),
      accountHints: widget.accountHints,
      fields: _fields,
      // The notice of the app is for the first step.
      notice:
          _setupNotice(latest) ??
          _shape(latest).why ??
          _transient ??
          (_later ? null : widget.notice),
      onSignedIn: widget.onSignedIn,
      passkeys: widget.passkeys,
      initialWait: _wait,
    );
  }

  @override
  Widget build(BuildContext context) {
    final strings = widget.strings;
    Widget message(
      String text, {
      bool busy = false,
      bool retry = false,
      String? retryLabel,
      String? key,
      String? announced,
    }) => SignInMessagePanel(
      key: ValueKey('flow-$key'),
      brand: widget.brand,
      background: widget.background,
      strings: strings,
      message: text,
      busy: busy,
      retry: retry ? (_mode == _Mode.ended ? _takeBack : _retry) : null,
      retryLabel: retryLabel,
      announced: announced,
    );
    final panel = switch (_mode) {
      _Mode.loading => message(strings.loading, busy: true, key: 'loading'),
      _Mode.unreachable => message(
        strings.unreachable,
        retry: true,
        key: 'unreachable',
      ),
      _Mode.refused => message(
        _held > 0 ? '$_refusal ${strings.waitCountdown(_held)}' : _refusal,
        retry: _held == 0,
        announced: _held > 0
            ? '$_refusal ${strings.waitCountdown(_heldSeconds)}'
            : null,
        key: 'refused',
      ),
      _Mode.nothingSetUp => message(
        strings.nothingSetUp,
        retry: true,
        key: 'nothing',
      ),
      _Mode.notUsable => message(
        strings.notUsable,
        retry: true,
        key: 'not-usable',
      ),
      _Mode.signedIn => message(strings.signedIn, key: 'signed-in'),
      _Mode.ended => message(
        _text('ended', null),
        retry: true,
        retryLabel: strings.startAgain,
        key: 'ended',
      ),
      _Mode.screen => _screen(),
    };
    return widget.frame?.call(context, panel) ?? panel;
  }

  @override
  void debugFillProperties(DiagnosticPropertiesBuilder properties) {
    super.debugFillProperties(properties);
    properties.add(EnumProperty<_Mode>('mode', _mode));
    properties.add(IntProperty('session', _session));
  }
}
