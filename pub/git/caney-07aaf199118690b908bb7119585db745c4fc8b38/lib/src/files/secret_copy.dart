import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

import '../timers/clock_timer.dart';
import '../windows/app_end.dart';
import 'clipboard_platform_io.dart'
    if (dart.library.js_interop) 'clipboard_platform_web.dart'
    as platform;
import 'clipboard_system.dart';
import 'clipboard_types.dart';
import 'secret_clearing.dart';

/// What `copySecret` came back with.
sealed class SecretCopyAnswer {
  const SecretCopyAnswer();
}

/// The secret is on the clipboard.
final class SecretCopied extends SecretCopyAnswer {
  const SecretCopied({required this.clearing, this.after, required this.place});

  /// Whether it goes again by itself: say it to the person as it is.
  final SecretClearing clearing;

  /// How long it stays; null where [clearing] is [SecretClearing.never].
  final Duration? after;

  /// Where it is from now on. With [SecretClearing.ifFocused] it turns to [SecretPlace.stays] as the window loses the focus: say that too.
  final ValueListenable<SecretPlace> place;
}

/// The app gave no secret: it is locked, the person said no, or the copy was called off while it was fetched, by [clearSecretCopy], as the app
/// closed or as the row of a `SecretText` went.
final class SecretNotGiven extends SecretCopyAnswer {
  const SecretNotGiven();
}

/// The app failed to fetch the secret.
final class SecretFetchFailed extends SecretCopyAnswer {
  const SecretFetchFailed();
}

/// The system did not take it, or something else was copied while it was fetched; what was on the clipboard is there still. Always so on a
/// phone.
final class SecretCopyRefused extends SecretCopyAnswer {
  const SecretCopyRefused();
}

/// Puts the secret that [fetch] gives on the clipboard, marked private, and takes it off again [clearAfter] it was copied: only while it is
/// what is there, and never what the person or a program copied later. Null: it stays.
///
/// Call it from the click or key, with the [context] of what it was in, and await nothing before it: fetch in [fetch], whose time the
/// browser waits. [fetch] gives null, or no text, where the secret is not to be had now. It never throws; an error of [fetch] is reported
/// by its type alone, since its message may hold the secret.
Future<SecretCopyAnswer> copySecret(
  BuildContext context,
  Future<String?> Function() fetch, {
  Duration? clearAfter = const Duration(seconds: 30),
}) => startSecretCopy(context, fetch, clearAfter).answer;

/// Takes the last secret [copySecret] copied off the clipboard now, as when the app locks itself, and calls off one that is still fetched.
///
/// True once no secret of [copySecret]'s is there: this took it off, something else was copied since, which stays, or there was none. False:
/// it is there still, or may be, as in a browser most often. Refused by the system, as on Windows while the screen is locked, it is tried
/// again until it is done, while the secret is certain to be what is there. What else the clipboard holds is never looked at, nor taken away.
///
/// [asked]: the person pressed a button that says it clears the clipboard. A browser that cannot tell whose the contents are then empties it
/// whatever is there; await nothing between the press and this.
Future<bool> clearSecretCopy({bool asked = false}) =>
    // A system that never answers a write or a clearing says nothing of where the secret is.
    _clearSecrets(asked).timeout(_patience, onTimeout: () => false);

const _patience = Duration(seconds: 5);

Future<bool> _clearSecrets(bool asked) async {
  // What is copied after this call is not meant.
  final last = _last, underWay = _underWay.toList();
  for (final each in underWay) {
    each.callOff();
  }
  // In the press itself: a browser waits for nothing.
  var cleared = asked ? last?.now(asked: true) : null;
  final gone = await Future.wait([for (final each in underWay) each.clear()]);
  cleared ??= last?.now();
  return await (cleared ?? Future.value(true)) && !gone.contains(false);
}

/// Whether the system takes a secret at all: a phone never does.
bool takesSecrets(BuildContext context) =>
    !platform.clipboardOf(context).system.neverTaken.contains(ClipKind.text);

/// [copySecret], which may be called off.
SecretCopying startSecretCopy(
  BuildContext context,
  Future<String?> Function() fetch,
  Duration? clearAfter,
) => SecretCopying(platform.clipboardOf(context), fetch, clearAfter);

final _underWay = <SecretCopying>{};

/// A secret on its way to the clipboard.
final class SecretCopying {
  SecretCopying(WholeClipboard clipboard, this._fetch, this._clearAfter) {
    _underWay.add(this);
    appEnd.add(clear);
    _answer.complete(
      _run(clipboard).whenComplete(() {
        _underWay.remove(this);
        appEnd.remove(clear);
      }),
    );
  }

  final Future<String?> Function() _fetch;
  final Duration? _clearAfter;
  final _off = Completer<String?>();
  _Copy? _copy;

  final _answer = Completer<SecretCopyAnswer>();
  Future<SecretCopyAnswer> get answer => _answer.future;

  /// What is fetched is dropped when it comes. One that is on the clipboard stays for its time.
  void callOff() {
    if (!_off.isCompleted) _off.complete();
  }

  /// Calls it off, and takes it off the clipboard where it came too late for that, whenever its write is over: whether it is not there.
  Future<bool> clear() async {
    callOff();
    await answer;
    return await _copy?.now() ?? true;
  }

  Future<SecretCopyAnswer> _run(WholeClipboard clipboard) async {
    SecretCopyAnswer refusal = const SecretCopyRefused();
    final system = clipboard.system;
    final written = system.follow((place) => _copy?._isAt(place));
    final answer = await clipboard.write(
      ClipboardOffer(
        text: ClipValue.later(() async {
          try {
            final secret = someText(
              await Future.any([Future.sync(_fetch), _off.future]),
            );
            if (secret == null) refusal = const SecretNotGiven();
            return secret;
          } catch (error, stack) {
            reportSecretError(error, stack);
            refusal = const SecretFetchFailed();
            return null;
          }
        }),
        isPrivate: true,
      ),
      fetchNow: true,
      fetchFirst: true,
      wanted: () => !_off.isCompleted,
      onThere: (offer) {
        _last?._end();
        _copy = _last = _Copy(system, offer, _clearAfter);
      },
    );
    final made = _copy;
    final works = written(written: made != null);
    if (made == null || answer is! ClipboardWritten) {
      return _off.isCompleted ? const SecretNotGiven() : refusal;
    }
    if (works == SecretClearing.never) made._isAt(SecretPlace.stays);
    final clearing = _clearAfter == null ? SecretClearing.never : works;
    return SecretCopied(
      clearing: clearing,
      after: clearing == SecretClearing.never ? null : _clearAfter,
      place: made.place,
    );
  }
}

/// Reports that a secret could not be fetched, without the words of [error].
void reportSecretError(Object error, StackTrace stack) => reportClipboardError(
  FlutterError(
    'A secret could not be fetched: ${error.runtimeType}. What the error says is left out, as it may hold the secret.',
  ),
  stack,
  'while fetching a secret',
);

_Copy? _last;

/// Forgets the copies without touching the clipboard, for `TestDesktopFiles`.
void forgetSecretCopy() {
  for (final each in _underWay.toList()) {
    each.callOff();
  }
  _last?._end();
}

// A secret on the clipboard, until it is gone.
final class _Copy {
  _Copy(this._system, this._offer, Duration? after)
    : place = ValueNotifier(SecretPlace.stays) {
    if (after == null) return;
    _goes();
    _next = ClockTimer(after, now);
  }

  final ValueNotifier<SecretPlace> place;

  final ClipboardSystem _system;
  ClipboardOffer? _offer;

  Timer? _next;
  AppLifecycleListener? _use;
  Future<bool>? _taking;

  static const _shortest = Duration(seconds: 1),
      _longest = Duration(seconds: 2);
  Duration _wait = _shortest;

  // It is to be cleared, by the end of the app at the latest.
  void _goes() {
    if (place.value == SecretPlace.going) return;
    place.value = SecretPlace.going;
    final atOnce = _system.takeBackAtOnce;
    appEnd.add(now, atOnce: atOnce == null ? null : () => atOnce(_offer!));
  }

  Future<bool> now({bool asked = false}) => asked
      ? _takeBack(asked: true)
      : _taking ??= _takeBack().whenComplete(() => _taking = null);

  Future<bool> _takeBack({bool asked = false}) async {
    if (place.value == SecretPlace.gone) return true;
    var gone = false;
    try {
      gone = await _system.takeBack(_offer, asked: asked);
    } catch (error, stack) {
      reportClipboardError(error, stack, 'while clearing the clipboard');
    }
    if (gone) {
      _end();
    } else if (_offer != null) {
      // Held while it is certain to be this one that is there. A clearing asked for is owed too, of a copy that was to stay.
      _goes();
      _again();
    }
    return place.value == SecretPlace.gone;
  }

  // Another program holds the clipboard, the screen is locked, or this one may have it only while it is in use.
  void _again() {
    _next?.cancel();
    _next = Timer(_wait, now);
    if (_wait < _longest) _wait *= 2;
    _use ??= AppLifecycleListener(
      onResume: () {
        _wait = _shortest;
        now();
      },
    );
  }

  void _isAt(SecretPlace at) {
    if (place.value == SecretPlace.gone) return;
    if (at == SecretPlace.gone) return _end();
    // Nothing is held of what is not cleared by itself.
    _letGo();
    place.value = at;
  }

  void _letGo() {
    _next?.cancel();
    _use?.dispose();
    _next = _use = _offer = null;
    appEnd.remove(now);
  }

  void _end() {
    if (place.value == SecretPlace.gone) return;
    _letGo();
    if (identical(_last, this)) _last = null;
    place.value = SecretPlace.gone;
  }
}
