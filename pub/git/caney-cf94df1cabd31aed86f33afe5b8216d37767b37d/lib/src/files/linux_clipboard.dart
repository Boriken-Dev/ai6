import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';

import 'clipboard_system.dart';
import 'clipboard_types.dart';
import 'desktop_hub.dart' show desktopFilesOf;
import 'linux_files.dart';
import 'secret_clearing.dart';

// The clipboard of every kind on Linux, over GTK 3. GTK asks this isolate for what the app put there as a program pastes it. Contents still
// to be fetched hold GTK's event back; it is given to GTK again once they are there, and GTK answers the program then.

/// What KDE's password programs put beside a password, and what this clipboard puts beside private contents.
const linuxPrivateTarget = 'x-kde-passwordManagerHint';

/// What this clipboard offers in place of a secret that is gone: something no program pastes.
const linuxClearedTarget = 'application/x-caney-cleared';

const _html = 'text/html', _png = 'image/png';

/// The targets [kind] is offered as; a paste asks for one of them.
List<String> linuxTargetsOf(ClipKind kind) => switch (kind) {
  ClipKind.text => const ['UTF8_STRING', 'text/plain'],
  ClipKind.html => const [_html],
  ClipKind.picture => const [_png],
  ClipKind.files => const [linuxCopiedFiles, linuxUriList],
};

// The targets a kind is read as, the best first.
const _wanted = {
  ClipKind.text: linuxTextTargets,
  ClipKind.html: [_html],
  ClipKind.picture: linuxPictureTargets,
  ClipKind.files: [linuxCopiedFiles, linuxUriList],
};

ClipKind? _kindOf(String target) => ClipKind.values
    .where((kind) => linuxTargetsOf(kind).contains(target))
    .firstOrNull;

/// The kinds a program offers with [targets].
Set<ClipKind> linuxKindsOf(List<String> targets) => {
  if (targets.any(linuxTextTargets.contains)) ClipKind.text,
  if (targets.contains(_html)) ClipKind.html,
  if (targets.any(linuxPictureTargets.contains)) ClipKind.picture,
  if (targets.contains(linuxCopiedFiles) || targets.contains(linuxUriList))
    ClipKind.files,
};

/// HTML as programs on Linux write it: UTF-8, or UTF-16 with its mark, and perhaps a zero at the end.
String linuxHtmlOf(Uint8List bytes) {
  final little = bytes.length >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE;
  final big = bytes.length >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF;
  final data = ByteData.sublistView(bytes);
  final text = little || big
      ? String.fromCharCodes([
          for (var at = 2; at + 1 < bytes.length; at += 2)
            data.getUint16(at, little ? Endian.little : Endian.big),
        ])
      : utf8.decode(bytes, allowMalformed: true);
  final end = text.indexOf('\u0000');
  return end < 0 ? text : text.substring(0, end);
}

/// The app's offer while GTK holds it.
final class LinuxOffer implements LinuxOwner {
  LinuxOffer(
    this.gtk,
    this.offer, {
    required this.onLost,
    this.patience = const Duration(seconds: 10),
  });

  final LinuxSelection gtk;
  final ClipboardOffer offer;
  final void Function(LinuxOffer offer) onLost;

  /// How long a program that pastes waits for contents that are fetched.
  final Duration patience;

  final _there = <ClipKind, Object?>{};
  final _waiting = <int>{};
  bool _lost = false, _resuming = false;

  /// The app gives these contents to nobody any more.
  bool withdrawn = false;

  List<String> get targets => [
    for (final kind in const [
      ClipKind.files,
      ClipKind.html,
      ClipKind.text,
      ClipKind.picture,
    ])
      if (offer[kind] != null) ...linuxTargetsOf(kind),
    if (offer.isPrivate || offer.later.isNotEmpty) linuxPrivateTarget,
  ];

  @override
  bool holds(String target, int request) {
    if (_resuming) return false;
    // `MULTIPLE` asks for several targets at once, which GTK then takes one by one: every kind is fetched for it.
    final waited = {
      for (final kind in offer.later)
        if (!_there.containsKey(kind) &&
            (target == 'MULTIPLE' || kind == _kindOf(target)))
          kind,
    };
    if (waited.isEmpty) return false;
    _waiting.add(request);
    // GTK calls this outside the engine's tasks, and what a future does next runs only after one: a timer makes one.
    Zone.root.createTimer(Duration.zero, () async {
      await Future.wait([
        for (final kind in waited)
          offer[kind]!.fetch!()
              .then((value) => _there[kind] = value)
              // Asked again by the next paste, which may find it there.
              .timeout(patience, onTimeout: () => null),
      ]);
      if (!_waiting.remove(request)) return;
      _resuming = true;
      try {
        gtk.resume(request);
      } finally {
        _resuming = false;
      }
    });
    return true;
  }

  @override
  Uint8List? dataOf(String target) {
    if (target == linuxPrivateTarget) return utf8.encode('secret');
    if (withdrawn) return null;
    final kind = _kindOf(target);
    if (kind == null) return null;
    final value = offer[kind]?.value ?? _there[kind];
    return switch (value) {
      null => null,
      final Uint8List png => png,
      // Without a charset several programs take it for another one.
      final String text when target == _html => utf8.encode(
        text.contains('charset')
            ? text
            : '<meta http-equiv="content-type" content="text/html; charset=utf-8">$text',
      ),
      final String text => utf8.encode(text),
      final List<String> paths => utf8.encode(_addresses(paths, target)),
      _ => null,
    };
  }

  static String _addresses(List<String> paths, String target) {
    final uris = paths
        .where((path) => path.isNotEmpty)
        .map((path) => Uri.file(path, windows: false));
    return target == linuxCopiedFiles
        ? 'copy\n${uris.join('\n')}'
        : uris.map((uri) => '$uri\r\n').join();
  }

  @override
  void lost() {
    if (_lost) return;
    _lost = true;
    final waiting = _waiting.toList();
    _waiting.clear();
    waiting.forEach(gtk.forget);
    onLost(this);
  }
}

final class _Cleared implements LinuxOwner {
  _Cleared(this._gone);

  final void Function() _gone;

  @override
  bool holds(String target, int request) => false;

  @override
  Uint8List? dataOf(String target) => null;

  @override
  void lost() => _gone();
}

/// The clipboard of a Linux app.
///
/// On Wayland a program hears of the clipboard, reads it and writes it only while a window of its own has the keyboard; on X11 at any time.
final class LinuxWholeClipboard extends ClipboardSystem {
  LinuxWholeClipboard(this.gtk, {Duration Function()? now})
    : _now = now ?? _running();

  final LinuxSelection gtk;

  /// The time that has gone by, by which the waits for the keyboard are measured.
  final Duration Function() _now;

  static Duration Function() _running() {
    final watch = Stopwatch()..start();
    return () => watch.elapsed;
  }

  void Function(ClipboardNews?)? _told;
  bool _listening = false;
  int _asked = 0, _changes = 0;
  LinuxOffer? _held;

  // Whether the clipboard holds the nothing that was put where a secret was.
  bool _emptied = false;

  @override
  bool get tells => true;

  @override
  Set<ClipKind> get neverTaken => const {};

  @override
  LaterContents get later => LaterContents.pasted;

  @override
  ClipboardOffer? get held => switch (_held) {
    final held? when !held.withdrawn => held.offer,
    _ => null,
  };

  @override
  set onChange(void Function(ClipboardNews? news)? told) {
    _told = told;
    if (told != null) _listen();
  }

  void _listen() {
    if (_listening) return;
    _listening = true;
    gtk.watchClipboard(_changed);
  }

  void _changed() {
    _changes++;
    if (_told == null) return;
    final asked = ++_asked;
    // Whose it is is asked once the targets are there: a compositor may say that the app's own are gone after it tells of the others'.
    gtk.readClipboardTargets((targets) {
      if (asked != _asked) return;
      _told?.call(
        gtk.ownsClipboard
            ? null
            : ClipboardNews(
                kinds: linuxKindsOf(targets ?? const []),
                isPrivate: targets?.contains(linuxPrivateTarget) ?? false,
              ),
      );
    });
  }

  @override
  Future<bool> write(ClipboardOffer offer) async {
    if (!gtk.mayUseClipboard) return false;
    final before = _held;
    final made = _held = LinuxOffer(
      gtk,
      offer,
      onLost: (lost) {
        if (identical(_held, lost)) _held = null;
      },
    );
    if (gtk.own(made.targets, made)) return true;
    _held = before;
    return false;
  }

  @override
  Future<ClipboardNote> noteChanges() async {
    _listen();
    final before = _changes;
    // Not waited for: what is fetched may ask the person for a password meanwhile.
    final there = gtk.tellsWithKeyboard ? _known() : null;
    return ClipboardNote(() async {
      if (!await _isInUse(_returns)) return true;
      // The window has the keyboard a moment before it is told of the clipboard.
      if (gtk.tellsWithKeyboard) await Future<void>.delayed(_step);
      if (_changes == before || gtk.ownsClipboard) return false;
      // Another program's window had the keyboard, and what this one is told as it comes back is the same whether something was copied
      // there or not. The same contents are what the person had when the copy was asked for.
      final was = await there;
      return was == null || !_same(was, await _known());
    });
  }

  // What another program has there is written over unasked: asking would have the write wait for that program. A copy it made before the
  // keyboard came is the older one, and within [_arrives] that is taken to be so.
  @override
  Future<bool>? get ready {
    if (gtk.mayUseClipboard || !gtk.keyboardComes) return null;
    final copiedSince = _noteOwn();
    // Not a keyboard found late: it may have left meanwhile, and the person copied elsewhere.
    return _isInUse(
      _arrives,
      soon: true,
      late: false,
    ).then((inUse) async => inUse && !await copiedSince());
  }

  // Notes what of the app's own the clipboard holds. What it gives says whether the app has copied there since, past this class too, as a
  // text field does by the engine. No other program is asked anything: GTK answers for the app's own itself.
  Future<bool> Function() _noteOwn() {
    final held = _held;
    // A field's copy is known by its contents: GTK tells a change of the app's own as the keyboard passes between the app's windows. The
    // same contents copied again are so not told from the earlier ones.
    final was = held == null && gtk.ownsClipboard ? _contents() : null;
    Future<bool> changed() async {
      final before = await was;
      return before == null || !_same(before, await _contents());
    }

    return () async {
      if (!gtk.ownsClipboard || _emptied) return false;
      if (held != null) return !identical(_held, held);
      // GTK is asked one thing at a time: a read that waits for a slow program comes first. What is not known by then is taken for a copy.
      return changed().timeout(_arrives, onTimeout: () => true);
    };
  }

  /// How long a write that was fetched waits for the keyboard to come back from the program that asked the person something.
  static const _returns = Duration(seconds: 3);

  /// How long anything waits for a keyboard that is on its way: a compositor may call a window active that does not get it.
  static const _arrives = Duration(milliseconds: 500);
  static const _step = Duration(milliseconds: 50);

  // Whether the app may use the clipboard, waiting [within] for that. [soon]: only while the keyboard is on its way. Without [late] a
  // keyboard first seen after [within] does not count.
  Future<bool> _isInUse(
    Duration within, {
    bool soon = false,
    bool late = true,
  }) async {
    final since = _now();
    bool over() => _now() - since >= within;
    while (!gtk.mayUseClipboard) {
      if (over() || (soon && !gtk.keyboardComes)) return false;
      await Future<void>.delayed(_step);
      if (!late && over()) return false;
    }
    return true;
  }

  // A program that never gives what it copied is as good as an unknown one.
  Future<Map<ClipKind, Uint8List>?> _known() =>
      _settled().timeout(_returns, onTimeout: () => null);

  // The press that gives the window the keyboard may be the one that asks for the copy: the change it is told of then comes under the read.
  Future<Map<ClipKind, Uint8List>?> _settled() async {
    for (var attempt = 0; attempt < 5; attempt++) {
      final before = _changes;
      final contents = await _contents();
      if (_changes == before) return contents;
    }
    return null;
  }

  // What is there, to be known again; null where that is not certain, and for private contents, which are not read.
  Future<Map<ClipKind, Uint8List>?> _contents() async {
    // Null is an empty clipboard: the compositor itself gives the targets.
    final targets = await _ask<List<String>>(gtk.readClipboardTargets);
    final kinds = linuxKindsOf(targets ?? const []);
    if (targets != null &&
        (kinds.isEmpty || targets.contains(linuxPrivateTarget))) {
      return null;
    }
    final contents = <ClipKind, Uint8List>{};
    for (final kind in kinds) {
      final target = _wanted[kind]!.firstWhere(targets!.contains);
      final data = await _ask<Uint8List>(
        (answer) => gtk.readClipboard(target, answer),
      );
      if (data == null) return null;
      contents[kind] = data;
    }
    return contents;
  }

  static bool _same(
    Map<ClipKind, Uint8List> was,
    Map<ClipKind, Uint8List>? now,
  ) =>
      now != null &&
      now.length == was.length &&
      was.entries.every((each) => listEquals(now[each.key], each.value));

  @override
  SecretClearing Function({required bool written}) follow(
    void Function(SecretPlace place) onPlace,
  ) =>
      ({required written}) => SecretClearing.onTime;

  // An app gives its contents itself, so nobody gets a secret from here on, whichever window is in use. A desktop that keeps a copy to put
  // back as the app ends lets go of it only for other contents, which Wayland takes from a window in use.
  @override
  Future<bool> takeBack(ClipboardOffer? written, {bool asked = false}) async {
    final held = _held;
    if (held == null || !identical(held.offer, written)) return true;
    held.withdrawn = true;
    if (!gtk.mayUseClipboard) return false;
    final empty = _Cleared(() => _emptied = false);
    if (!gtk.own(const [linuxClearedTarget], empty)) return false;
    _emptied = true;
    _held = null;
    return true;
  }

  Future<T?> _ask<T>(void Function(void Function(T?) answer) ask) {
    final done = Completer<T?>();
    ask(done.complete);
    Zone.root.createTimer(Duration.zero, () {});
    return done.future;
  }

  @override
  Future<ClipboardAnswer> read(ClipboardQuery query) async {
    _listen();
    for (var attempt = 0; attempt < 3; attempt++) {
      final before = _changes;
      final (answer, targets) = await _readOnce(query);
      if (targets == null) return answer;
      // Each kind is asked for by itself: with another copy in between, the contents of one would be given with the mark of the other.
      final now = await _ask<List<String>>(gtk.readClipboardTargets);
      if (_changes == before && setEquals(now?.toSet(), targets.toSet())) {
        return answer;
      }
    }
    return const ClipboardRefused();
  }

  // The answer, and the targets it is of; null for an answer that gives nothing away.
  Future<(ClipboardAnswer, List<String>?)> _readOnce(
    ClipboardQuery query,
  ) async {
    // What GTK has then may be of before: the compositor tells only the program in use of a change. A keyboard that is late does here:
    // unlike a write, a read takes nothing away.
    if (!await _isInUse(_arrives, soon: true)) {
      return (const ClipboardRefused(), null);
    }
    final targets = await _ask<List<String>>(gtk.readClipboardTargets);
    // GTK says the same of an empty clipboard and of a program that does not answer.
    if (targets == null) {
      return (const ClipboardRead(ClipboardContents()), null);
    }
    final isPrivate = targets.contains(linuxPrivateTarget);
    if (isPrivate && !query.alsoPrivate) {
      return (const ClipboardIsPrivate(), null);
    }
    final tooLarge = <ClipKind>{};
    Future<(String, Uint8List)?> of(ClipKind kind) async {
      if (!query.kinds.contains(kind)) return null;
      final target = _wanted[kind]!.where(targets.contains).firstOrNull;
      if (target == null) return null;
      final data = await _ask<Uint8List>(
        (answer) => gtk.readClipboard(target, answer),
      );
      if (data == null || data.isEmpty) return null;
      if (data.length <= query.maxBytes) return (target, data);
      tooLarge.add(kind);
      return null;
    }

    // One at a time: GTK takes one question at a time.
    final text = await of(ClipKind.text);
    final html = await of(ClipKind.html);
    final picture = await of(ClipKind.picture);
    final files = await of(ClipKind.files);
    final answer = ClipboardRead(
      ClipboardContents(
        text: text == null
            ? null
            : someText(utf8.decode(text.$2, allowMalformed: true)),
        html: html == null ? null : someText(linuxHtmlOf(html.$2)),
        picture: switch (picture) {
          null => null,
          (_png, final data) => data,
          (_, final data) => await convertAway(gtk.pngOf, data),
        },
        files: switch (files) {
          null => const [],
          (linuxCopiedFiles, final data) => desktopFilesOf(
            linuxPathsOfCopiedFiles(data),
          ),
          (_, final data) => desktopFilesOf(linuxPathsOfUriList(data)),
        },
        isPrivate: isPrivate,
      ),
      tooLarge: tooLarge,
    );
    return (answer, targets);
  }
}
