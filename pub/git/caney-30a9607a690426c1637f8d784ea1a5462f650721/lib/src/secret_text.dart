import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/scheduler.dart';
import 'package:material_ui/material_ui.dart';

import '../look.dart';
import '../shell.dart' show ShellLook, ShellWords, ToolButton;
import '../windows.dart' show AppWindows;
import 'files/secret_clearing.dart';
import 'files/secret_copy.dart';
import 'secret_ink.dart';
import 'shell/focus_ring.dart';
import 'timers/clock_timer.dart';
import 'windows/attention_io.dart'
    if (dart.library.js_interop) 'windows/attention_web.dart'
    show appAttention;

/// A secret the person may read and copy, for the end of a `SettingsRow`, a cell of an `ItemTable` or a detail: dots, always as many, with a
/// button that reveals it and one that copies it.
///
/// It is asked of [fetch] at each press and held only while it is seen. It hides again [hideAfter] it was revealed; as the button is pressed
/// again; at once when no window of the app can be seen, a page or a dialog opens over it, or its section is left; and after [awayAfter] with
/// no window of the app in use.
class SecretText extends StatefulWidget {
  const SecretText({
    super.key,
    required this.id,
    required this.name,
    required this.fetch,
    this.hideAfter = const Duration(seconds: 30),
    this.clearAfter = const Duration(seconds: 30),
    this.style,
  });

  /// How long the app may be out of use while a secret is seen: enough to type it into the program beside, too short to walk away from.
  static const awayAfter = Duration(seconds: 15);

  /// Which secret it is, the item's id and the field: another one hides what is seen of the one before.
  final String id;

  /// What it is, for a screen reader and the buttons: "Password of mail.example".
  final String name;

  /// Gives the secret as it is to be seen or copied. Null, or no text: it is not to be had now, as while the app is locked, which is said in
  /// [ShellWords.secretRefused]. What it throws is said as [ShellWords.secretFailed] and reported by its type alone.
  final Future<String?> Function() fetch;

  final Duration hideAfter;

  /// When a copy goes from the clipboard, as for [copySecret]; null: it stays.
  final Duration? clearAfter;

  /// Over the theme's `bodyMedium` in `monospace`: a font of the app's own, for one.
  final TextStyle? style;

  @override
  State<SecretText> createState() => _SecretTextState();
}

// What is said in place of the dots.
enum _Says { nothing, waiting, refused, failed, copied, notCopied, cleared }

class _SecretTextState extends State<SecretText> {
  static const _said = Duration(seconds: 5);

  // An answer that comes this soon needs no word of waiting.
  static const _soon = Duration(milliseconds: 300);

  late final AppLifecycleListener _life;
  ValueListenable<bool> _attention = appAttention;
  bool _shown = true;

  // The route this is in and those around it: a dialog over the whole app covers a frame's section without a word to the section's own.
  List<ModalRoute<Object?>> _routes = const [];
  SecretHold? _held;
  _Says _says = _Says.nothing;
  SecretCopied? _copied;

  // The last copy while it is one that was to go again: that it stays after all is said for as long as it does.
  SecretCopied? _followed;
  Timer? _hides, _away, _unsay;

  /// The latest reveal and the latest copy: what comes of an earlier one is dropped.
  Object? _revealing;
  SecretCopying? _copying;

  // The last press that copies or clears: what an earlier one came to is not said over it.
  Object? _press;

  // Runs for a moment after a press of the copy button: the next one within it is a double click's.
  Timer? _pressed;

  // Whether the last build drew a secret.
  bool _isDrawn = false;

  @override
  void initState() {
    super.initState();
    _life = AppLifecycleListener(onHide: _hidden);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final attention = AppWindows.maybeOf(context)?.attended ?? appAttention;
    // Off under a page that covers this one, and in a section that is not shown.
    _shown = TickerMode.valuesOf(context).enabled;
    // One that is still waited for may have opened that page itself, to unlock the app.
    if (_held != null && (!_shown || attention != _attention)) _hide();
    _attention = attention;
  }

  @override
  void didUpdateWidget(SecretText old) {
    super.didUpdateWidget(old);
    if (old.id != widget.id) {
      _hide();
      _copying?.callOff();
      _copying = null;
      _follow(null);
      _say(_Says.nothing);
    }
  }

  @override
  void dispose() {
    _hide();
    _copying?.callOff();
    _follow(null);
    _unsay?.cancel();
    _pressed?.cancel();
    _life.dispose();
    super.dispose();
  }

  // The value goes at once, whether or not a frame comes after.
  void _leave() {
    if (_held == null && _revealing == null) return;
    _hide();
    final scheduler = SchedulerBinding.instance;
    if (scheduler.schedulerPhase == SchedulerPhase.persistentCallbacks) {
      // A page comes over this one while the app is built.
      scheduler.addPostFrameCallback((_) {
        if (mounted) setState(() {});
      });
      return;
    }
    setState(() {});
  }

  void _hidden() {
    _leave();
    // No frame comes by itself while the app is hidden, for what was let go of just before either.
    if (_isDrawn) SchedulerBinding.instance.scheduleWarmUpFrame();
  }

  // The page this is in, or one around it, goes under another: told before that one moves.
  void _covers(AnimationStatus status) {
    if (status.isForwardOrCompleted) _leave();
  }

  bool get _covered => _routes.any((route) => !route.isCurrent);

  // Looks after each frame that is drawn anyway, while the secret of this time, [hides], is seen.
  void _watch(Timer hides) => WidgetsBinding.instance.addPostFrameCallback((_) {
    if (!identical(_hides, hides)) return;
    !_shown || _covered ? _leave() : _watch(hides);
  });

  static List<ModalRoute<Object?>> _routesOf(BuildContext context) {
    final routes = <ModalRoute<Object?>>[];
    for (BuildContext? at = context; at != null;) {
      final route = ModalRoute.of(at);
      if (route != null) routes.add(route);
      at = route?.navigator?.context;
    }
    return routes;
  }

  void _attended() {
    _away?.cancel();
    _away = _attention.value ? null : ClockTimer(SecretText.awayAfter, _leave);
  }

  void _hide() {
    if (_held case final held?) {
      _attention.removeListener(_attended);
      for (final route in _routes) {
        route.secondaryAnimation?.removeStatusListener(_covers);
      }
      held.drop();
    }
    final revealing = _revealing != null;
    _held = _revealing = null;
    if (revealing) _sayNoMore();
    _hides?.cancel();
    _away?.cancel();
    _hides = _away = null;
  }

  void _follow(SecretCopied? copied) {
    _followed?.place.removeListener(_placed);
    _followed = copied?..place.addListener(_placed);
  }

  void _placed() => setState(() {
    if (_followed!.place.value == SecretPlace.gone) _follow(null);
    if (_says == _Says.copied) _say(_Says.nothing);
  });

  bool get _stays => _followed?.place.value == SecretPlace.stays;

  Future<void> _clear() async {
    // In the press itself, as the copy is.
    final press = _press = Object();
    final cleared = await clearSecretCopy(asked: true);
    if (!mounted || _press != press) return;
    setState(() => _say(cleared ? _Says.cleared : _Says.failed, until: _said));
  }

  // What a copy came to is said to its end, whatever became of a reveal beside it.
  void _sayNoMore() {
    if (_says == _Says.copied) return;
    _say(_copying == null ? _Says.nothing : _Says.waiting);
  }

  // Says it until the time is up, or until the next press.
  void _say(_Says says, {Duration? until}) {
    _unsay?.cancel();
    _says = says;
    _unsay = until == null
        ? null
        : Timer(until, () => setState(() => _says = _Says.nothing));
  }

  void _wait() {
    _say(_Says.nothing);
    _unsay = Timer(_soon, () => setState(() => _says = _Says.waiting));
  }

  Future<void> _reveal() async {
    if (_held != null || _revealing != null) return setState(_hide);
    final asked = Object();
    setState(() {
      _wait();
      _revealing = asked;
    });
    String? secret;
    var failed = false;
    try {
      secret = await widget.fetch();
    } catch (error, stack) {
      reportSecretError(error, stack);
      failed = true;
    }
    if (!mounted || _revealing != asked) return;
    setState(() {
      _revealing = null;
      if (secret == null || secret.isEmpty) {
        return _say(failed ? _Says.failed : _Says.refused);
      }
      _sayNoMore();
      _routes = _routesOf(context);
      if (_covered) return;
      _held = SecretHold(secret);
      for (final route in _routes) {
        route.secondaryAnimation?.addStatusListener(_covers);
      }
      _watch(_hides = ClockTimer(widget.hideAfter, _leave));
      _attention.addListener(_attended);
      // Nobody may be here any more as it comes.
      _attended();
    });
  }

  Future<void> _copy() async {
    if (_pressed?.isActive ?? false) return;
    _pressed = Timer(_soon, () {});
    _press = null;
    // It may never come: this press is for a new one.
    _copying?.callOff();
    final shown = _held?.secret;
    final clearAfter = widget.clearAfter;
    // Called before anything else: a browser gives its clipboard to the press alone.
    final asked = startSecretCopy(
      context,
      shown == null ? widget.fetch : () async => shown,
      clearAfter,
    );
    setState(() {
      _revealing = null;
      _wait();
      _copying = asked;
    });
    final answer = await asked.answer;
    if (!mounted || _copying != asked) return;
    setState(() {
      _copying = null;
      switch (answer) {
        case SecretCopied():
          _copied = answer;
          _follow(
            clearAfter == null || answer.place.value == SecretPlace.gone
                ? null
                : answer,
          );
          _say(_Says.copied, until: _said);
        case SecretNotGiven():
          _say(_Says.refused);
        case SecretFetchFailed():
          _say(_Says.failed);
        case SecretCopyRefused():
          _say(_Says.notCopied);
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final look = LookTokens.of(context);
    final words = ShellWords.of(context);
    final theme = Theme.of(context).textTheme;
    final style = (theme.bodyMedium ?? const TextStyle())
        .copyWith(fontFamily: 'monospace', color: look.text)
        .merge(widget.style);
    final held = _held;
    _isDrawn = held != null;
    final open = held != null || _revealing != null;
    final says = switch (_says) {
      _Says.nothing => _stays ? words.secretCopiedStays : null,
      _Says.waiting => words.secretWaiting,
      _Says.refused => words.secretRefused,
      _Says.failed => words.secretFailed,
      _Says.copied => switch (_copied!.clearing) {
        SecretClearing.onTime => words.secretCopied(_copied!.after!),
        SecretClearing.ifFocused => words.secretCopiedIfFocused(
          _copied!.after!,
        ),
        SecretClearing.never => words.secretCopiedStays,
      },
      _Says.notCopied => words.secretNotCopied,
      _Says.cleared => words.secretCleared,
    };
    final wrong = const {
      _Says.refused,
      _Says.failed,
      _Says.notCopied,
    }.contains(_says);
    final message = says == null
        ? null
        : Semantics(
            liveRegion: true,
            child: Text(
              says,
              style: theme.bodySmall?.copyWith(
                color: wrong ? look.danger : look.muted,
              ),
            ),
          );
    return Row(
      mainAxisSize: MainAxisSize.min,
      // In a width that is given the buttons keep their place at its end.
      mainAxisAlignment: MainAxisAlignment.spaceBetween,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Flexible(
          child: ConstrainedBox(
            constraints: BoxConstraints(minHeight: ToolButton.sizeOf(context)),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              mainAxisAlignment: MainAxisAlignment.center,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                if (held != null)
                  SecretPicture(
                    held,
                    name: widget.name,
                    style: style,
                    line: look.accent,
                    ground: ShellLook.of(context).selected,
                  )
                else if (message == null || _stays)
                  Semantics(
                    container: true,
                    label: words.secretHidden(widget.name),
                    excludeSemantics: true,
                    child: SelectionContainer.disabled(
                      child: Text(
                        '•' * 10,
                        maxLines: 1,
                        softWrap: false,
                        overflow: TextOverflow.clip,
                        style: style.copyWith(color: look.muted),
                      ),
                    ),
                  ),
                ?message,
                if (_stays)
                  Padding(
                    padding: const EdgeInsets.only(top: 6, bottom: 4),
                    child: OutlinedButton(
                      style: ButtonStyle(
                        side: ringSide(
                          context,
                          themed: Theme.of(context).outlinedButtonTheme.style,
                        ),
                      ),
                      onPressed: _clear,
                      child: Text(words.secretClear),
                    ),
                  ),
              ],
            ),
          ),
        ),
        Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            const SizedBox(width: 8),
            ToolButton(
              icon: open
                  ? Icons.visibility_off_outlined
                  : Icons.visibility_outlined,
              tooltip: open
                  ? words.secretHide(widget.name)
                  : words.secretShow(widget.name),
              onPressed: _reveal,
            ),
            ToolButton(
              icon: _says == _Says.copied ? Icons.check : Icons.copy,
              tooltip: words.secretCopy(widget.name),
              onPressed: _copy,
            ),
          ],
        ),
      ],
    );
  }
}
