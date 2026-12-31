import 'dart:async';
import 'dart:ui' show SemanticsRole;

import 'package:flutter/foundation.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../secret_field.dart';
import '../shell/focus_ring.dart';
import 'background.dart';
import 'chrome.dart';
import 'countdown.dart';
import 'model.dart';
import 'passkey.dart';

/// Below this width the methods are a picker, not tabs.
const double signInNarrowWidth = 480;

/// More methods than this are a picker, not tabs.
const int signInMostTabs = 4;

/// A sign-in screen that takes data and callbacks and knows no product's routes.
///
/// [methods] are offered in order (one tab each, or a picker when the screen is narrow or there are more than
/// [signInMostTabs]); [callbacks] answers the selected one with what the person entered, and the screen shows the
/// [SignInResult]. A [SignInNextStep] result moves the screen to [SignInStep.next] with the methods it names. [fields]
/// are asked below the first step's own. Light or dark follows the surrounding [Theme].
class SignInScreen extends StatefulWidget {
  SignInScreen({
    required this.methods,
    required this.callbacks,
    required this.brand,
    this.step = const SignInStep.first(),
    this.background,
    this.strings = const SignInStrings(),
    this.accountHints = const [AutofillHints.username],
    this.notice,
    this.onSignedIn,
    this.passkeys,
    this.fields = const [],
    this.initialWait,
    super.key,
  }) : assert(methods.isNotEmpty, 'a sign-in offers at least one method'),
       assert(
         {for (final field in fields) field.id}.length == fields.length,
         'each field has an id of its own',
       ),
       assert(
         methods.every((m) => callbacks.offers(m.kind)),
         'every method offered has a callback',
       );

  final List<SignInMethod> methods;
  final SignInCallbacks callbacks;
  final SignInBrand brand;
  final SignInStep step;
  final SignInBackground? background;
  final SignInStrings strings;

  /// The [AutofillHints] of the account field, for example `[AutofillHints.email, AutofillHints.username]`.
  final List<String> accountHints;

  /// A notice shown above the button when the screen appears, for example the reason a refusal gave before the screen was
  /// shown. A new value replaces what the notice says; its action is a button inside it.
  final SignInNotice? notice;

  /// Called once after a callback answered [SignedIn] and the autofill context was finished.
  final VoidCallback? onSignedIn;

  /// The passkey authenticator; [PasskeyAuthenticator.platform] when null.
  final PasskeyAuthenticator? passkeys;

  /// Further fields of the app's on the first step, below the method's own, in order. Each has an id of its own.
  final List<SignInField> fields;

  /// A wait the screen begins with: counted down before it takes an attempt. Read once, when the screen is first made.
  final SignInWait? initialWait;

  @override
  State<SignInScreen> createState() => _SignInScreenState();
}

class _SignInScreenState extends State<SignInScreen> {
  bool _certificateTried = false;
  final _account = TextEditingController();
  var _secret = TextEditingController();
  final _secretFocus = FocusNode();
  final _accountFocus = FocusNode();

  /// What each of the app's fields holds, and its focus, by id.
  final _extra = <String, ({TextEditingController text, FocusNode focus})>{};
  late List<SignInMethod> _methods = widget.methods;
  late SignInStep _step = widget.step;
  int _index = 0;
  bool _busy = false;
  bool _done = false;
  late String? _message = widget.notice?.message;
  late SignInNoticeAction? _action = widget.notice?.action;
  late bool _error = widget.notice?.error ?? true;
  bool _reveal = false;
  int _waitLeft = 0;
  int _waitSeconds = 0;
  String? _waitText;
  Timer? _timer;

  SignInMethod get _method => _methods[_index];
  String? get _knownAccount => _step.account;
  PasskeyAuthenticator get _passkeys =>
      widget.passkeys ?? PasskeyAuthenticator.platform;

  @override
  void initState() {
    super.initState();
    _account.addListener(_typed);
    _secret.addListener(_typed);
    _keepFields();
    if (widget.initialWait case SignInWait(:final seconds, :final message)) {
      if (seconds > 0) _beginWait(seconds, message);
    }
  }

  // Fires for typing and for a password manager's fill alike: both change a controller.
  void _typed() {
    if (!mounted) return;
    // A change made while the tree builds is drawn by that build.
    if (SchedulerBinding.instance.schedulerPhase ==
        SchedulerPhase.persistentCallbacks) {
      return;
    }
    setState(() {});
  }

  static bool _asksSecret(SignInMethodKind kind) => switch (kind) {
    SignInMethodKind.password ||
    SignInMethodKind.totp ||
    SignInMethodKind.recoveryCode ||
    SignInMethodKind.accessKey => true,
    SignInMethodKind.certificate ||
    SignInMethodKind.passkey ||
    SignInMethodKind.proxy ||
    SignInMethodKind.negotiate ||
    SignInMethodKind.account => false,
  };

  /// The app's fields are the first step's, as the account is.
  List<SignInField> get _shownFields => _step.isNext ? const [] : widget.fields;

  /// The first of the app's fields that may not be empty and is.
  SignInField? get _wanted {
    for (final field in _shownFields) {
      if (!field.optional && _extra[field.id]!.text.text.trim().isEmpty) {
        return field;
      }
    }
    return null;
  }

  /// Makes a controller for each field that has none, drops those of fields that went, and gives an untouched one the
  /// first value that is new.
  void _keepFields([List<SignInField> before = const []]) {
    final ids = {for (final field in widget.fields) field.id};
    for (final id in _extra.keys.toList()) {
      if (!ids.contains(id)) _dropField(id);
    }
    for (final field in widget.fields) {
      final kept = _extra[field.id];
      if (kept == null) {
        _extra[field.id] = (
          text: TextEditingController(text: field.value)..addListener(_typed),
          focus: FocusNode(),
        );
        continue;
      }
      for (final old in before) {
        if (old.id == field.id &&
            old.value != field.value &&
            kept.text.text == old.value) {
          kept.text.text = field.value;
        }
      }
    }
  }

  // After the frame that draws the form without it.
  void _dropField(String id) {
    final gone = _extra.remove(id)!;
    SchedulerBinding.instance.addPostFrameCallback((_) {
      gone.text.dispose();
      gone.focus.dispose();
    });
  }

  /// Enter sends or goes to a missing field. From an app field, check the method's own fields first.
  void _enter({bool fromExtra = false}) {
    if (fromExtra) {
      if (_needsAccount && _accountName.isEmpty) {
        _accountFocus.requestFocus();
        return;
      }
      if (_asksSecret(_method.kind) && _secret.text.isEmpty) {
        _secretFocus.requestFocus();
        return;
      }
    }
    if (_wanted case final field?) {
      _extra[field.id]!.focus.requestFocus();
      return;
    }
    unawaited(_submit());
  }

  /// Whether what the current method needs from the person is entered.
  bool get _filled {
    if (_needsAccount && _account.text.trim().isEmpty) return false;
    if (_wanted != null) return false;
    return switch (_method.kind) {
      SignInMethodKind.password ||
      SignInMethodKind.totp ||
      SignInMethodKind.recoveryCode ||
      SignInMethodKind.accessKey => _secret.text.isNotEmpty,
      SignInMethodKind.certificate ||
      SignInMethodKind.passkey ||
      SignInMethodKind.proxy ||
      SignInMethodKind.negotiate ||
      SignInMethodKind.account => true,
    };
  }

  @override
  void didUpdateWidget(SignInScreen old) {
    super.didUpdateWidget(old);
    _keepFields(old.fields);
    final sameKinds = listEquals(
      [for (final m in old.methods) m.kind],
      [for (final m in widget.methods) m.kind],
    );
    if (!sameKinds || old.step != widget.step) {
      _methods = widget.methods;
      _step = widget.step;
      _index = 0;
      _clearSecret();
      _message = null;
    } else if (!listEquals(old.methods, widget.methods)) {
      // Only the words changed: what was typed, the step and the choice stay.
      _methods = [
        for (final m in _methods)
          widget.methods.firstWhere((w) => w.kind == m.kind, orElse: () => m),
      ];
    }
    if (old.notice != widget.notice) {
      final notice = widget.notice;
      _say(
        notice?.message,
        error: notice?.error ?? true,
        action: notice?.action,
      );
    } else if (_action != null && identical(_action, old.notice?.action)) {
      // The same notice with a new closure: keep what is shown, call the new one.
      _action = widget.notice?.action;
    }
  }

  @override
  void dispose() {
    _timer?.cancel();
    _account.dispose();
    _secret.dispose();
    _secretFocus.dispose();
    _accountFocus.dispose();
    _extra.keys.toList().forEach(_dropField);
    super.dispose();
  }

  void _clearSecret() {
    _reveal = false;
    final old = _secret;
    old.removeListener(_typed);
    old.clear();
    // Changing the controller clears undo history and keeps the field's input connection.
    _secret = TextEditingController.fromValue(old.value)..addListener(_typed);
    SchedulerBinding.instance.addPostFrameCallback((_) => old.dispose());
  }

  bool get _needsAccount =>
      _knownAccount == null &&
      switch (_method.kind) {
        SignInMethodKind.password || SignInMethodKind.account => true,
        // A code on a later step belongs to the sign-in that waits.
        SignInMethodKind.totp || SignInMethodKind.recoveryCode => !_step.isNext,
        SignInMethodKind.certificate ||
        SignInMethodKind.passkey ||
        SignInMethodKind.proxy ||
        SignInMethodKind.negotiate ||
        SignInMethodKind.accessKey => false,
      };

  void _select(int index) {
    if (index == _index || _busy) return;
    setState(() {
      _index = index;
      _clearSecret();
      if (_waitLeft == 0) _message = null;
    });
  }

  void _say(String? text, {bool error = true, SignInNoticeAction? action}) {
    _message = text;
    _error = error;
    _action = text == null ? null : action;
  }

  void _startWait(int seconds, String? text) {
    _timer?.cancel();
    _waitText = text ?? widget.strings.waitMessage;
    _waitSeconds = seconds;
    _waitLeft = seconds > 0 ? seconds : 0;
    if (seconds <= 0) return;
    final countdown = Countdown(seconds);
    _timer = Timer.periodic(const Duration(seconds: 1), (timer) {
      if (!mounted) return;
      setState(() {
        _waitLeft = countdown.left;
        if (_waitLeft == 0) {
          timer.cancel();
          _say(widget.strings.waitOver, error: false);
        }
      });
    });
  }

  /// Counts [seconds] down under [text], with no attempt taken meanwhile.
  void _beginWait(int seconds, String? text) {
    _startWait(seconds, text);
    _message = _waitText;
    _error = true;
    _action = null;
  }

  void _endWait() {
    _timer?.cancel();
    _waitLeft = 0;
  }

  /// Back in the field once it is enabled again: the frame that ends the answer's wait draws it so. The secret's,
  /// or the account's where the name is all that is asked.
  void _focusSecret() {
    final FocusNode field;
    if (_asksSecret(_method.kind)) {
      field = _secretFocus;
    } else if (_method.kind == SignInMethodKind.account && _needsAccount) {
      field = _accountFocus;
    } else {
      return;
    }
    SchedulerBinding.instance.addPostFrameCallback((_) {
      if (mounted && !_busy) field.requestFocus();
    });
  }

  String get _accountName => (_knownAccount ?? _account.text).trim();

  Future<void> _submit() async {
    if (_busy || _done || _waitLeft > 0) return;
    // The button is off while a field is empty; the keyboard action reaches here too.
    if (!_filled) return;
    final kind = _method.kind;
    // Only a method that asks for the account has one typed; for the others the account is the step's, or not known.
    final account = _knownAccount ?? (_needsAccount ? _accountName : '');
    final secret = _secret.text;
    final callbacks = widget.callbacks;
    await _run(() async {
      switch (kind) {
        case SignInMethodKind.password:
          return callbacks.password!(account, secret);
        case SignInMethodKind.totp:
          return callbacks.totp!(account, secret);
        case SignInMethodKind.recoveryCode:
          return callbacks.recoveryCode!(account, secret);
        case SignInMethodKind.certificate:
          return callbacks.certificate!(_knownAccount);
        case SignInMethodKind.passkey:
          return callbacks.passkey!(_knownAccount, _passkeys);
        case SignInMethodKind.proxy:
          return callbacks.proxy!(_knownAccount);
        case SignInMethodKind.negotiate:
          return callbacks.negotiate!(_knownAccount);
        case SignInMethodKind.accessKey:
          return callbacks.accessKey!(_knownAccount, secret);
        case SignInMethodKind.account:
          return callbacks.account!(account);
      }
    }, account: account);
  }

  void _startAgain() {
    if (_busy) return;
    setState(() {
      // On a screen the app started at a next step the first step's methods are the app's to give.
      if (!widget.step.isNext) {
        _methods = widget.methods;
        _step = const SignInStep.first();
        _index = 0;
      }
      _clearSecret();
      // A new sign-in: if the server still holds this person back, its answer to the next attempt says so.
      _endWait();
      _say(null);
    });
    widget.callbacks.startAgain?.call();
  }

  Future<void> _run(
    Future<SignInResult> Function() call, {
    required String account,
  }) async {
    final strings = widget.strings;
    final bound = account;
    setState(() {
      _busy = true;
      _message = null;
      if (_method.kind == SignInMethodKind.certificate) {
        _certificateTried = true;
      }
    });
    SignInResult? result;
    try {
      result = await call();
    } on PasskeyCancelled {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _say(strings.passkeyCancelled, error: false);
      });
      return;
    } on Object catch (error, stack) {
      // Told to the developer alone: the person can do nothing about a fault of the program.
      if (kDebugMode && (error is Error || error is PasskeySiteRefused)) {
        debugPrint('caney: a sign-in ended with $error\n$stack');
      }
      if (!mounted) return;
      setState(() {
        _busy = false;
        _clearSecret();
        _say(
          error is PasskeySiteRefused ? strings.passkeySite : strings.failed,
        );
      });
      _focusSecret();
      return;
    }
    if (!mounted) return;
    switch (result) {
      case SignedIn():
        setState(() {
          _busy = false;
          _done = true;
          _clearSecret();
          _say(strings.signedIn, error: false);
        });
        TextInput.finishAutofillContext(shouldSave: true);
        widget.onSignedIn?.call();
      case SignInRefused(:final message, :final action):
        setState(() {
          _busy = false;
          _clearSecret();
          _say(message, action: action);
        });
        _focusSecret();
      case SignInWait(:final seconds, :final message):
        setState(() {
          _busy = false;
          _clearSecret();
          _beginWait(seconds, message);
        });
      case SignInNextStep(:final methods, :final account):
        final offered = [
          for (final m in methods)
            if (widget.callbacks.offers(m.kind)) m,
        ];
        setState(() {
          _busy = false;
          _clearSecret();
          if (offered.isEmpty) {
            _say(strings.failed);
          } else {
            _methods = offered;
            _index = 0;
            // Nothing typed and nothing given: nobody has named the account.
            _step = SignInStep.next(
              account: account ?? (bound.isEmpty ? null : bound),
            );
            _say(null);
          }
        });
    }
  }

  @override
  Widget build(BuildContext context) {
    return SignInChrome(
      brand: widget.brand,
      background: widget.background,
      builder: _content,
    );
  }

  Widget _content(BuildContext context, ThemeData theme) {
    final strings = widget.strings;
    final text = theme.textTheme;
    final scheme = theme.colorScheme;
    return AutofillGroup(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          ...signInHeader(widget.brand, strings, theme),
          if (_step.isNext) ...[
            const SizedBox(height: 4),
            Text(
              strings.signingInAs(_knownAccount ?? ''),
              textAlign: TextAlign.center,
              style: text.bodyMedium?.copyWith(color: scheme.onSurfaceVariant),
            ),
          ],
          const SizedBox(height: 16),
          if (_methods.length > 1) _selector(context, scheme),
          if (_methods.length > 1) const SizedBox(height: 16),
          _form(context, theme),
        ],
      ),
    );
  }

  /// The message above the button, in a live region that exists before it has anything to say so a screen reader announces it.
  Widget _notice(ThemeData theme) {
    final scheme = theme.colorScheme;
    final strings = widget.strings;
    final message = _message;
    final action = _action;
    final background = _error
        ? scheme.errorContainer
        : scheme.secondaryContainer;
    final foreground = _error
        ? scheme.onErrorContainer
        : scheme.onSecondaryContainer;
    // While it counts down, the screen reader is told the reason once, with the time as it began; the number drawn is not read.
    final announced = _waitLeft > 0 && message != null
        ? '$message ${strings.waitCountdown(_waitSeconds)}'
        : null;
    return Semantics(
      liveRegion: true,
      container: true,
      label: announced,
      excludeSemantics: announced != null,
      child: message == null
          ? const SizedBox(height: 0)
          : Padding(
              padding: const EdgeInsets.only(bottom: 12),
              child: DecoratedBox(
                key: const ValueKey('sign-in-notice'),
                decoration: BoxDecoration(
                  color: background,
                  borderRadius: BorderRadius.circular(8),
                ),
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 12,
                    vertical: 8,
                  ),
                  child: Row(
                    children: [
                      Icon(
                        _error ? Icons.error_outline : Icons.info_outline,
                        size: 18,
                        color: foreground,
                      ),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              _waitLeft > 0
                                  ? '$message ${strings.waitCountdown(_waitLeft)}'
                                  : message,
                              style: theme.textTheme.bodyMedium?.copyWith(
                                color: foreground,
                              ),
                            ),
                            if (action != null)
                              SelectionContainer.disabled(
                                child: TextButton(
                                  key: const ValueKey('sign-in-notice-action'),
                                  onPressed: action.onPressed,
                                  style:
                                      TextButton.styleFrom(
                                        foregroundColor: foreground,
                                        padding: EdgeInsets.zero,
                                        minimumSize: const Size(48, 36),
                                        alignment: Alignment.centerLeft,
                                      ).copyWith(
                                        side: ringSide(
                                          context,
                                          themed: theme.textButtonTheme.style,
                                        ),
                                      ),
                                  child: Text(action.label),
                                ),
                              ),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
    );
  }

  Widget _selector(BuildContext context, ColorScheme scheme) =>
      SelectionContainer.disabled(child: _methodChoice(context, scheme));

  Widget _methodChoice(BuildContext context, ColorScheme scheme) {
    return LayoutBuilder(
      builder: (context, box) {
        final picker =
            MediaQuery.sizeOf(context).width < signInNarrowWidth ||
            _methods.length > signInMostTabs;
        if (picker) {
          return InputDecorator(
            decoration: InputDecoration(
              labelText: widget.strings.chooseMethod,
              border: const OutlineInputBorder(),
              contentPadding: const EdgeInsets.symmetric(
                horizontal: 12,
                vertical: 4,
              ),
            ),
            child: DropdownButtonHideUnderline(
              child: DropdownButton<int>(
                key: const ValueKey('sign-in-picker'),
                isExpanded: true,
                value: _index,
                onChanged: _busy ? null : (i) => _select(i ?? _index),
                items: [
                  for (var i = 0; i < _methods.length; i++)
                    DropdownMenuItem(value: i, child: Text(_methods[i].label)),
                ],
              ),
            ),
          );
        }
        return Semantics(
          role: SemanticsRole.tabBar,
          container: true,
          child: Wrap(
            alignment: WrapAlignment.center,
            spacing: 8,
            runSpacing: 4,
            children: [
              for (var i = 0; i < _methods.length; i++)
                _Tab(
                  key: ValueKey('sign-in-tab-${_methods[i].kind.id}'),
                  label: _methods[i].label,
                  selected: i == _index,
                  enabled: !_busy,
                  onTap: () => _select(i),
                ),
            ],
          ),
        );
      },
    );
  }

  Widget _form(BuildContext context, ThemeData theme) {
    final strings = widget.strings;
    final kind = _method.kind;
    // The name is all there is to type: Enter in it sends.
    final nameAlone = kind == SignInMethodKind.account;
    final children = <Widget>[];
    // What is pressed is not text.
    void pressed(Widget button) =>
        children.add(SelectionContainer.disabled(child: button));
    if (_needsAccount) {
      children.add(
        TextField(
          key: const ValueKey('sign-in-account'),
          controller: _account,
          focusNode: _accountFocus,
          enabled: !_busy,
          autofillHints: widget.accountHints,
          keyboardType: TextInputType.emailAddress,
          textInputAction: nameAlone
              ? TextInputAction.done
              : TextInputAction.next,
          onSubmitted: nameAlone ? (_) => _enter() : null,
          autocorrect: false,
          enableSuggestions: false,
          decoration: InputDecoration(
            labelText: strings.account,
            border: const OutlineInputBorder(),
          ),
        ),
      );
      if (!nameAlone) children.add(const SizedBox(height: 12));
    }
    switch (kind) {
      case SignInMethodKind.password:
        children.add(
          _secretField(
            strings.password,
            obscure: true,
            hints: const [AutofillHints.password],
            toggle: true,
          ),
        );
      case SignInMethodKind.totp:
        children.add(
          _secretField(
            strings.code,
            hints: const [AutofillHints.oneTimeCode],
            keyboard: TextInputType.number,
          ),
        );
      case SignInMethodKind.recoveryCode:
        children.add(_secretField(strings.recoveryCode));
      case SignInMethodKind.certificate:
        children.add(
          Text(strings.certificateNote, textAlign: TextAlign.center),
        );
      case SignInMethodKind.proxy:
        children.add(Text(strings.proxyNote, textAlign: TextAlign.center));
      case SignInMethodKind.negotiate:
        children.add(Text(strings.negotiateNote, textAlign: TextAlign.center));
      case SignInMethodKind.accessKey:
        children.add(
          _secretField(
            strings.accessKey,
            obscure: true,
            hints: const [AutofillHints.password],
            toggle: true,
            show: strings.showAccessKey,
            hide: strings.hideAccessKey,
          ),
        );
      case SignInMethodKind.account:
        break;
      case SignInMethodKind.passkey:
        if (!_passkeys.available) {
          children.add(
            Text(strings.passkeyUnavailable, textAlign: TextAlign.center),
          );
        }
    }
    for (final field in _shownFields) {
      if (children.isNotEmpty) children.add(const SizedBox(height: 12));
      children.add(_extraField(field));
    }
    children.add(const SizedBox(height: 16));
    children.add(_notice(theme));
    final unavailable =
        kind == SignInMethodKind.passkey && !_passkeys.available;
    final label = switch (kind) {
      SignInMethodKind.certificate =>
        _certificateTried
            ? strings.certificateRetry
            : strings.certificateButton,
      SignInMethodKind.passkey => strings.passkeyButton,
      SignInMethodKind.proxy => strings.proxyButton,
      SignInMethodKind.negotiate => strings.negotiateButton,
      _ => strings.submit,
    };
    pressed(
      FilledButton(
        key: const ValueKey('sign-in-submit'),
        style: ButtonStyle(
          side: ringSide(
            context,
            themed: theme.filledButtonTheme.style,
            filled: true,
          ),
        ),
        onPressed: _busy || _done || _waitLeft > 0 || unavailable || !_filled
            ? null
            : _submit,
        child: _busy
            ? Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  const SizedBox(
                    width: 16,
                    height: 16,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  ),
                  const SizedBox(width: 8),
                  Text(strings.working),
                ],
              )
            : Text(label),
      ),
    );
    if (_step.isNext && widget.callbacks.startAgain != null) {
      children.add(const SizedBox(height: 8));
      pressed(
        TextButton(
          key: const ValueKey('sign-in-start-again'),
          style: ButtonStyle(
            side: ringSide(context, themed: theme.textButtonTheme.style),
          ),
          onPressed: _busy || _done ? null : _startAgain,
          child: Text(strings.startAgain),
        ),
      );
    }
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: children,
    );
  }

  Widget _extraField(SignInField field) {
    final kept = _extra[field.id]!;
    return TextField(
      key: ValueKey('sign-in-field-${field.id}'),
      controller: kept.text,
      focusNode: kept.focus,
      enabled: !_busy,
      // Null, not empty: no password manager is told of the field at all.
      autofillHints: field.autofillHints.isEmpty ? null : field.autofillHints,
      autocorrect: false,
      enableSuggestions: false,
      textInputAction: TextInputAction.done,
      onChanged: field.onChanged,
      onSubmitted: (_) => _enter(fromExtra: true),
      decoration: InputDecoration(
        labelText: field.label,
        border: const OutlineInputBorder(),
      ),
    );
  }

  Widget _secretField(
    String label, {
    bool obscure = false,
    List<String>? hints,
    TextInputType? keyboard,
    bool toggle = false,
    String? show,
    String? hide,
  }) {
    final strings = widget.strings;
    final showWords = show ?? strings.showPassword;
    final hideWords = hide ?? strings.hidePassword;
    return SecretField(
      builder: (context, menu) => TextField(
        key: ValueKey('sign-in-secret-${_method.kind.id}'),
        controller: _secret,
        contextMenuBuilder: menu,
        focusNode: _secretFocus,
        enabled: !_busy,
        obscureText: obscure && !_reveal,
        autofillHints: hints,
        keyboardType: keyboard,
        autocorrect: false,
        enableSuggestions: false,
        textInputAction: TextInputAction.done,
        onSubmitted: (_) => _enter(),
        decoration: InputDecoration(
          labelText: label,
          border: const OutlineInputBorder(),
          suffixIcon: toggle
              // The name is the icon's label: a desktop takes a tooltip for help text, not for a name.
              ? Tooltip(
                  message: _reveal ? hideWords : showWords,
                  excludeFromSemantics: true,
                  child: IconButton(
                    key: const ValueKey('sign-in-show-password'),
                    style: ButtonStyle(
                      side: ringSide(
                        context,
                        themed: Theme.of(context).iconButtonTheme.style,
                      ),
                    ),
                    icon: Icon(
                      _reveal
                          ? Icons.visibility_off_outlined
                          : Icons.visibility_outlined,
                      semanticLabel: _reveal ? hideWords : showWords,
                    ),
                    onPressed: _busy
                        ? null
                        : () => setState(() => _reveal = !_reveal),
                  ),
                )
              : null,
        ),
      ),
    );
  }
}

class _Tab extends StatelessWidget {
  const _Tab({
    required this.label,
    required this.selected,
    required this.enabled,
    required this.onTap,
    super.key,
  });

  final String label;
  final bool selected;
  final bool enabled;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Semantics(
      role: SemanticsRole.tab,
      selected: selected,
      inMutuallyExclusiveGroup: true,
      button: true,
      enabled: enabled,
      label: label,
      onTap: enabled ? onTap : null,
      child: FocusRing(
        radius: BorderRadius.circular(8),
        child: InkWell(
          onTap: enabled ? onTap : null,
          borderRadius: BorderRadius.circular(8),
          // The node above says the tap and the words; the ink's focus joins that node.
          excludeFromSemantics: true,
          child: ExcludeSemantics(
            child: Container(
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
              decoration: BoxDecoration(
                border: Border(
                  bottom: BorderSide(
                    color: selected ? scheme.primary : Colors.transparent,
                    width: 2,
                  ),
                ),
              ),
              child: Text(
                label,
                style: TextStyle(
                  color: selected ? scheme.onSurface : scheme.onSurfaceVariant,
                  fontWeight: selected ? FontWeight.w600 : FontWeight.w400,
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
