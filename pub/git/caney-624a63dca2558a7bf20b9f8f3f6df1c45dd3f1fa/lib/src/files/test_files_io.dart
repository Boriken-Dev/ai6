import 'dart:async';
import 'dart:ui' show Offset, PlatformDispatcher;

import 'package:flutter/foundation.dart';

import 'desktop_hub.dart';
import 'listen_io.dart';
import 'pasted_picture.dart';
import 'window_file.dart';

/// Drops and pastes on a desktop for an app's widget tests, in place of the system's until [dispose].
///
/// The app's `FileDropArea`s and `FilePasteArea`s and caney's rules run as in the app: the innermost area at a point, the
/// innermost focused area for a paste, files alone kept from the field, text beside them given only with `alsoWithText`. Nothing
/// of the system is registered or read. Make one in `setUp` and dispose it in `tearDown`; one at a time.
///
/// A drop: [over] as the drag moves, [leave] as it goes, [drop] to let go, each at a point of a view in its logical pixels. Pump
/// after them for an area's `builder` to be drawn again. A paste: [copy] what the clipboard holds, then press the platform's paste
/// key with the `WidgetTester` (Ctrl+V or Shift+Insert, Cmd+V where `defaultTargetPlatform` was macOS as this was made);
/// `clipboardFiles` reads the same clipboard.
final class TestDesktopFiles {
  /// Puts the stand-ins in place. [filesOf] makes the files of the paths dropped and pasted; by default each is the file at its
  /// path, its size read from the disk when there is one.
  ///
  /// With [answersLate] the clipboard answers as Linux's does: a paste key that may carry files is held from the field, and
  /// `clipboardFiles` waits, until [answer]. A test may let the key go before that, as a quick tap does.
  TestDesktopFiles({
    List<WindowFile> Function(List<String> paths)? filesOf,
    this.answersLate = false,
  }) : _filesOf = filesOf ?? desktopFilesOf {
    if (_current != null) {
      throw StateError('another TestDesktopFiles is in place: dispose it');
    }
    _current = this;
    _files = DesktopFiles(
      drops: _drops,
      clipboard: _clipboard,
      pasteKeys: defaultTargetPlatform == TargetPlatform.macOS
          ? macPasteKeys
          : windowsPasteKeys,
      say: said.add,
      filesOf: _filesOf,
    );
    desktopFilesForTesting = _files;
  }

  static TestDesktopFiles? _current;

  /// Whether the clipboard answers only at [answer].
  final bool answersLate;

  final List<WindowFile> Function(List<String> paths) _filesOf;
  late final DesktopFiles _files;
  late final _drops = _Drops();
  late final _clipboard = answersLate ? _LateClipboard(this) : _Clipboard(this);

  /// What caney said for the developer (a drop target another plug-in holds, say), in order.
  final said = <String>[];

  /// The view of a call that names none: the implicit view, the one a `WidgetTester` draws in.
  static int get _defaultView =>
      PlatformDispatcher.instance.implicitView?.viewId ?? 0;

  /// Whether an area of the view [viewId] listens for drops (the default view when null).
  bool listening({int? viewId}) =>
      _drops.sinks.containsKey(viewId ?? _defaultView);

  /// A drag of [paths] over [where] in the view [viewId]: entering, or moving when it is over the view already. Answers whether an
  /// area would take it there; [copyAllowed] false is a source that only moves, which no area takes.
  bool over(
    List<String> paths,
    Offset where, {
    int? viewId,
    bool copyAllowed = true,
  }) {
    final view = viewId ?? _defaultView;
    final sink = _drops.sinks[view];
    if (sink == null) return false;
    _drops.at = where;
    final allowed = copyAllowed ? dropEffectCopy : 2;
    final effect = _drops.entered.add(view)
        ? sink.enter(_Paths(paths), 0, 0, allowed)
        : sink.over(0, 0, allowed);
    return effect == dropEffectCopy;
  }

  /// The drag leaves the view [viewId] without a drop.
  void leave({int? viewId}) {
    final view = viewId ?? _defaultView;
    if (_drops.entered.remove(view)) _drops.sinks[view]?.leave();
  }

  /// Drops [paths] at [where] in the view [viewId], entering there first if the drag was not over it. Answers whether an area
  /// took them; that area's `onFiles` has run by then.
  bool drop(
    List<String> paths,
    Offset where, {
    int? viewId,
    bool copyAllowed = true,
  }) {
    final view = viewId ?? _defaultView;
    final sink = _drops.sinks[view];
    if (sink == null) return false;
    if (!_drops.entered.contains(view)) {
      over(paths, where, viewId: view, copyAllowed: copyAllowed);
    }
    _drops.entered.remove(view);
    _drops.at = where;
    final effect = sink.drop(
      _Paths(paths),
      0,
      0,
      copyAllowed ? dropEffectCopy : 2,
    );
    return effect == dropEffectCopy;
  }

  /// Puts on the clipboard files by their [paths], else a PNG [picture], and [text] beside either or alone; an empty call
  /// empties it.
  void copy({List<String> paths = const [], Uint8List? picture, String? text}) {
    _clipboard
      ..paths = paths
      ..picture = paths.isEmpty ? picture : null
      ..text = text ?? ''
      ..held = false;
  }

  /// Whether another program holds the clipboard open: a paste then gives no files and the key goes on to the field.
  set clipboardHeld(bool held) => _clipboard.held = held;

  /// Answers every read that waits, with what the clipboard held as it was asked; pump after it. An area's `onFiles` runs then,
  /// and in the same turn the field gets the key when the paste is its own too. A [StateError] when nothing waits.
  void answer() {
    final clipboard = _clipboard;
    if (clipboard is! _LateClipboard || clipboard.waiting.isEmpty) {
      throw StateError('no paste waits for the clipboard');
    }
    clipboard.answer();
  }

  /// How many times a paste read the clipboard.
  int get clipboardReads => _clipboard.reads;

  /// Puts the system's drops and pastes back.
  void dispose() {
    if (!identical(_current, this)) return;
    _current = null;
    if (identical(desktopFilesForTesting, _files)) {
      desktopFilesForTesting = null;
    }
  }
}

final class _Paths implements DropData {
  const _Paths(this.paths);

  @override
  final List<String> paths;

  @override
  bool get hasFiles => paths.isNotEmpty;
}

// A window is its view's id; points are given as they are, in the view's logical pixels.
final class _Drops implements DropSystem {
  final sinks = <int, DropSink>{};
  final entered = <int>{};
  Offset at = Offset.zero;

  @override
  int windowOf(int viewId) => viewId + 1;

  @override
  bool onWindowThread(int window) => true;

  @override
  int register(int window, DropSink sink) {
    sinks[window - 1] = sink;
    return 0;
  }

  @override
  String failure(int result) => 'failed $result';

  @override
  void revoke(int window) {
    sinks.remove(window - 1);
    entered.remove(window - 1);
  }

  @override
  Offset toView(int window, int x, int y) => at;
}

base class _Clipboard implements ClipboardReader {
  _Clipboard(this.owner);

  final TestDesktopFiles owner;
  List<String> paths = const [];
  Uint8List? picture;
  String text = '';
  bool held = false;
  int reads = 0;

  @override
  ClipContents? read({required bool withText}) {
    reads++;
    if (held) return null;
    final hasText = text.isNotEmpty;
    final hasFiles = paths.isNotEmpty || picture != null;
    if (!hasFiles || (hasText && !withText)) {
      return (hasText: hasText, hasFiles: hasFiles, files: const []);
    }
    return (
      hasText: hasText,
      hasFiles: true,
      files: paths.isNotEmpty
          ? owner._filesOf(paths)
          : [PastedPicture.png(picture!)],
    );
  }
}

final class _LateClipboard extends _Clipboard implements LaterClipboardReader {
  _LateClipboard(super.owner);

  final waiting = <void Function()>[];

  void answer() {
    final all = waiting.toList();
    waiting.clear();
    for (final each in all) {
      each();
    }
  }

  @override
  bool get mayHoldFiles => paths.isNotEmpty || picture != null;

  @override
  Future<ClipContents?> readLater({required bool withText}) {
    final held = read(withText: withText);
    final done = Completer<ClipContents?>();
    waiting.add(() => done.complete(held));
    return done.future;
  }
}
