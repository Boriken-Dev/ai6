import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';

import 'clipboard_system.dart';
import 'clipboard_types.dart';
import 'desktop_hub.dart' show desktopFilesOf;
import 'linux_files.dart';

// The clipboard of every kind on Linux, over GTK 3. GTK asks this isolate for what the app put there as a program pastes it. Contents still
// to be fetched hold GTK's event back; it is given to GTK again once they are there, and GTK answers the program then.

/// What KDE's password programs put beside a password, and what this clipboard puts beside private contents.
const linuxPrivateTarget = 'x-kde-passwordManagerHint';

const _html = 'text/html', _png = 'image/png';

/// The targets [kind] is offered as; a paste asks for one of them.
List<String> linuxTargetsOf(ClipKind kind) => switch (kind) {
  ClipKind.text => const ['UTF8_STRING', 'text/plain'],
  ClipKind.html => const [_html],
  ClipKind.picture => const [_png],
  ClipKind.files => const [linuxCopiedFiles, linuxUriList],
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

/// The clipboard of a Linux app.
///
/// On Wayland a program hears of the clipboard, reads it and writes it only while a window of its own has the keyboard; on X11 at any time.
final class LinuxWholeClipboard extends ClipboardSystem {
  LinuxWholeClipboard(this.gtk);

  final LinuxSelection gtk;
  void Function(ClipboardNews?)? _told;
  bool _listening = false;
  int _asked = 0, _changes = 0;
  LinuxOffer? _held;

  @override
  bool get tells => true;

  @override
  Set<ClipKind> get neverTaken => const {};

  @override
  LaterContents get later => LaterContents.pasted;

  @override
  ClipboardOffer? get held => _held?.offer;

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
    // What GTK has then may be of before: the compositor tells only the program in use of a change.
    if (!gtk.mayUseClipboard) return (const ClipboardRefused(), null);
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
    Future<(String, Uint8List)?> of(ClipKind kind, List<String> wanted) async {
      if (!query.kinds.contains(kind)) return null;
      final target = wanted.where(targets.contains).firstOrNull;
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
    final text = await of(ClipKind.text, linuxTextTargets);
    final html = await of(ClipKind.html, const [_html]);
    final picture = await of(ClipKind.picture, linuxPictureTargets);
    final files = await of(ClipKind.files, const [
      linuxCopiedFiles,
      linuxUriList,
    ]);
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
