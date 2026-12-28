import 'dart:async';
import 'dart:isolate';

import 'package:flutter/foundation.dart';

import 'clipboard_types.dart';
import 'secret_clearing.dart';
import 'window_file.dart';

/// What a read asks for.
typedef ClipboardQuery = ({
  Set<ClipKind> kinds,
  int maxBytes,
  bool alsoPrivate,
});

/// When a system fetches contents that come later: as they are pasted, itself while it writes them, or never.
enum LaterContents { pasted, written, never }

/// What was on the clipboard as contents for it began to be fetched.
final class ClipboardNote {
  const ClipboardNote(this.changed, {this.end = _nothing});

  /// Whether somebody else has changed it since, or may have; false where the system does not tell, or its write looks after it itself.
  final Future<bool> Function() changed;

  /// Called once, when nothing is asked of it any more.
  final void Function() end;

  static void _nothing() {}
}

/// One system's clipboard, for contents of every kind. The rules that are the same everywhere are in [WholeClipboard].
abstract base class ClipboardSystem {
  const ClipboardSystem();

  /// Whether it tells of changes.
  bool get tells;

  /// Tells [told] of each change from now on: the news of somebody else's contents, or null for the app's own. Null stops it.
  set onChange(void Function(ClipboardNews? news)? told);

  Future<ClipboardAnswer> read(ClipboardQuery query);

  /// The app's own offer while it is what the clipboard holds.
  ClipboardOffer? get held;

  /// The kinds it takes in no way.
  Set<ClipKind> get neverTaken;

  LaterContents get later;

  /// Notes what is there now.
  Future<ClipboardNote> noteChanges() async => ClipboardNote(() async => false);

  /// The engine has just put text there for the app.
  void copiedByEngine() {}

  /// What a [write] has to wait for a moment now, or null; it answers whether the write may be made then.
  Future<bool>? get ready => null;

  /// Puts [offer] there, which has only what the two above allow; false leaves the clipboard as it was.
  Future<bool> write(ClipboardOffer offer);

  /// For a [write] that is to be taken back, called before it, in the same click. What it gives is called after the write, [written] or
  /// refused, and says when a [takeBack] works. A system that names no owner calls [onPlace] when it is not certain any more that the copy
  /// is still the app's ([SecretPlace.stays]), and when it is certain that it is not ([SecretPlace.gone]).
  SecretClearing Function({required bool written}) follow(
    void Function(SecretPlace place) onPlace,
  ) =>
      ({required written}) => SecretClearing.never;

  /// Takes [written] off the clipboard only while it is certain to be what is there. True once it is not there any more, whoever took it
  /// away; false when it is there, or may be. [asked]: the person pressed a button that clears the clipboard, whatever is there; for a
  /// system that cannot tell. [written] is null once such a system said that it stays.
  Future<bool> takeBack(ClipboardOffer? written, {bool asked = false}) async =>
      false;

  /// [takeBack] before the call is over, for an app whose window is destroyed under it. Null where a system has none: there the app is told
  /// of its end in time.
  void Function(ClipboardOffer written)? get takeBackAtOnce => null;
}

/// A system whose clipboard is not reached: a phone, and an app under `flutter test` with no stand-in.
final class NoClipboard extends ClipboardSystem {
  const NoClipboard();

  @override
  bool get tells => false;

  @override
  set onChange(void Function(ClipboardNews? news)? told) {}

  @override
  Future<ClipboardAnswer> read(ClipboardQuery query) async =>
      const ClipboardRefused();

  @override
  ClipboardOffer? get held => null;

  @override
  Set<ClipKind> get neverTaken => ClipKind.values.toSet();

  @override
  LaterContents get later => LaterContents.never;

  @override
  Future<bool> write(ClipboardOffer offer) async => false;
}

/// [offer] with each value that comes later fetched at most once.
ClipboardOffer heldOffer(ClipboardOffer offer) => ClipboardOffer(
  text: _once(offer.text),
  html: _once(offer.html),
  picture: _once(offer.picture),
  files: _once(offer.files),
  isPrivate: offer.isPrivate,
);

ClipValue<T>? _once<T extends Object>(ClipValue<T>? value) {
  final fetch = value?.fetch;
  if (fetch == null) return value;
  Future<T?>? asked;
  return ClipValue.later(() => asked ??= _fetch(fetch));
}

Future<T?> _fetch<T extends Object>(Future<T?> Function() fetch) async {
  try {
    return await fetch();
  } catch (error, stack) {
    reportClipboardError(
      error,
      stack,
      'while fetching contents for the clipboard',
    );
    return null;
  }
}

void reportClipboardError(Object error, StackTrace stack, String what) {
  FlutterError.reportError(
    FlutterErrorDetails(
      exception: error,
      stack: stack,
      library: 'caney',
      context: ErrorDescription(what),
    ),
  );
}

Future<ClipValue<T>?> _now<T extends Object>(ClipValue<T>? value) async {
  final fetch = value?.fetch;
  if (fetch == null) return value;
  final got = await _fetch(fetch);
  return got == null ? null : ClipValue(got);
}

/// [convert] of [data] in another isolate. The closure has these two alone: one made where a listener of the app's is in sight takes that
/// along, and an object that cannot be sent refuses the whole read.
Future<Uint8List?> convertAway(
  Uint8List? Function(Uint8List data) convert,
  Uint8List data,
) => Isolate.run(() => convert(data));

/// The clipboard with the rules every system shares.
final class WholeClipboard {
  WholeClipboard(this.system, {this.filesOf = _noFiles}) {
    watch = _Watch(system);
  }

  final ClipboardSystem system;

  /// The files at the paths of the app's own offer.
  final List<WindowFile> Function(List<String> paths) filesOf;
  late final ClipboardWatch watch;
  int _writes = 0;
  Future<void>? _copying;

  static List<WindowFile> _noFiles(List<String> paths) => const [];
  static bool _always() => true;

  Future<ClipboardAnswer> read(ClipboardQuery query) async {
    try {
      // The app's own contents are read from the app: a system may ask this thread for them while the thread waits.
      if (system.held case final held?) return await _readOwn(held, query);
      final answer = await system.read(query);
      // Contents are those of the moment they were read at, whatever the app copied since.
      if (answer is ClipboardRead) return answer;
      // A write of the app's own may have landed while the read waited: what the system then says of it, as that it is private, is not so.
      if (system.held case final held?) return await _readOwn(held, query);
      return answer;
    } catch (error, stack) {
      reportClipboardError(error, stack, 'while reading the clipboard');
      return const ClipboardRefused();
    }
  }

  /// Runs [copy], by which the engine puts text there: a write of the app's like the others, so an older one gives way to it and a later
  /// one waits for it.
  Future<void> copyByEngine(Future<void> Function() copy) {
    _writes++;
    final copied = copy().then((_) => system.copiedByEngine());
    late final Future<void> ended;
    ended = _copying = copied.then((_) {}, onError: (_) {}).whenComplete(() {
      if (identical(_copying, ended)) _copying = null;
    });
    return copied;
  }

  /// [fetchFirst] fetches contents for later before the write where they could be fetched at the paste too, [wanted] says whether they are
  /// still to be written then, and [onThere] is given what is on the clipboard, for [ClipboardSystem.takeBack].
  Future<ClipboardWriteAnswer> write(
    ClipboardOffer offer, {
    required bool fetchNow,
    bool fetchFirst = false,
    bool Function() wanted = _always,
    void Function(ClipboardOffer there)? onThere,
  }) async {
    if (offer.kinds.isEmpty) {
      throw ArgumentError.value(offer, 'offer', 'must hold something');
    }
    final never = offer.kinds.intersection(system.neverTaken);
    final when = system.later == LaterContents.pasted && fetchFirst
        ? LaterContents.never
        : system.later;
    final later = when == LaterContents.pasted
        ? const <ClipKind>{}
        : offer.later;
    if (never.isNotEmpty || (later.isNotEmpty && !fetchNow)) {
      return ClipboardWriteUnavailable(kinds: never, later: later);
    }
    final number = ++_writes;
    if (_copying case final copying?) {
      await copying;
      if (number != _writes) return const ClipboardWriteRefused();
    }
    var given = offer;
    if (later.isNotEmpty && when == LaterContents.never) {
      final note = await system.noteChanges();
      try {
        final (text, html, picture, files) = await (
          _now(offer.text),
          _now(offer.html),
          _now(offer.picture),
          _now(offer.files),
        ).wait;
        given = ClipboardOffer(
          text: text,
          html: html,
          picture: picture,
          files: files,
          isPrivate: offer.isPrivate,
        );
        // What was copied while these were fetched is newer, and stays.
        if (given.kinds.isEmpty ||
            await note.changed() ||
            number != _writes ||
            !wanted()) {
          return const ClipboardWriteRefused();
        }
      } finally {
        note.end();
      }
    }
    try {
      if (system.ready case final ready?) {
        if (!await ready || number != _writes || !wanted()) {
          return const ClipboardWriteRefused();
        }
      }
      final held = heldOffer(given);
      if (!await system.write(held)) return const ClipboardWriteRefused();
      onThere?.call(held);
      return ClipboardWritten(
        fetchedNow: {
          for (final kind in later)
            if (held[kind] case final value?
                when value.value != null || await value.fetch!() != null)
              kind,
        },
      );
    } catch (error, stack) {
      reportClipboardError(error, stack, 'while writing the clipboard');
      return const ClipboardWriteRefused();
    }
  }
}

/// [text], or null when there is none in it.
String? someText(String? text) => text == null || text.isEmpty ? null : text;

extension on WholeClipboard {
  Future<ClipboardAnswer> _readOwn(
    ClipboardOffer held,
    ClipboardQuery query,
  ) async {
    if (held.isPrivate && !query.alsoPrivate) return const ClipboardIsPrivate();
    final tooLarge = <ClipKind>{};
    Future<T?> value<T extends Object>(
      ClipKind kind,
      ClipValue<T>? of,
      int Function(T value) size,
    ) async {
      if (!query.kinds.contains(kind)) return null;
      final got = of?.value ?? await of?.fetch?.call();
      if (got == null || size(got) <= query.maxBytes) return got;
      tooLarge.add(kind);
      return null;
    }

    final text = await value(ClipKind.text, held.text, (it) => it.length * 2);
    final html = await value(ClipKind.html, held.html, (it) => it.length * 2);
    final picture = await value(
      ClipKind.picture,
      held.picture,
      (it) => it.length,
    );
    final files = await value(ClipKind.files, held.files, (_) => 0);
    return ClipboardRead(
      ClipboardContents(
        text: someText(text),
        html: someText(html),
        picture: picture,
        files: files == null ? const [] : filesOf(files),
        isPrivate: held.isPrivate,
      ),
      tooLarge: tooLarge,
    );
  }
}

final class _Watch extends ChangeNotifier implements ClipboardWatch {
  _Watch(this._system);

  final ClipboardSystem _system;
  ClipboardNews? _value;

  @override
  bool get available => _system.tells;

  @override
  ClipboardNews? get value => _value;

  // Told each time, although the news may read the same: the contents are others.
  void _tell(ClipboardNews? news) {
    if (news == null && _value == null) return;
    _value = news;
    notifyListeners();
  }

  @override
  void addListener(VoidCallback listener) {
    final first = !hasListeners;
    super.addListener(listener);
    if (first && available) _system.onChange = _tell;
  }

  @override
  void removeListener(VoidCallback listener) {
    super.removeListener(listener);
    if (hasListeners || !available) return;
    _system.onChange = null;
    _value = null;
  }
}
