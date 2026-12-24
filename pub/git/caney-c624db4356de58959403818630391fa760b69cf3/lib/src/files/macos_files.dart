import 'dart:convert';
import 'dart:ui' show Offset, PlatformDispatcher;

import 'package:flutter/foundation.dart';

import 'desktop_hub.dart';
import 'pasted_picture.dart';
import 'rules.dart';
import 'window_file.dart';

// Drops and pastes on macOS: caney's plug-in puts a drop view over each Flutter view that has an area and asks Dart for the
// operation as AppKit asks it, synchronously, on the main thread where Flutter runs Dart; Dart reads the pasteboard through it.

/// What a drag carries, as the drop view tells it: nothing usable, files with a path, or files only promised (`NSFilePromiseReceiver`).
const macCarriesNothing = 0, macCarriesFiles = 1, macCarriesPromises = 2;

/// What [MacFilesCalls.attach] answers: attached, another plug-in registered the view for drags, or no Flutter view there.
const macAttached = 0, macTaken = 1, macNoView = 2;

/// What a paste found: nothing to give, the paths of files, a PNG, or a TIFF.
const macPasteNothing = 0, macPastePaths = 1, macPastePng = 2, macPasteTiff = 3;

/// The calls a drop view makes, by index.
enum MacDragCall { enter, over, leave, drop, closing }

/// What the pasteboard holds for a paste. [kind] is one of the `macPaste` values; [payload] holds the paths (each ended by a zero
/// byte) or the picture. With files, [text] is the pasteboard's text for Dart to judge; with a picture, [hasText] says whether there
/// is text, and the picture is left out when there is and it was not asked for.
typedef MacPasteboardContents = ({
  int kind,
  bool hasText,
  String text,
  Uint8List payload,
});

/// The calls of caney's macOS plug-in that the drops and pastes make: over `dart:ffi` in an app, stand-ins in tests.
abstract interface class MacFilesCalls {
  /// Whether the plug-in has answered and can be called.
  bool get ready;

  /// Whether Dart runs on the main thread, where AppKit calls the drop views.
  bool get onMainThread;

  /// The `NSWindow` of the view [viewId], as an address, or 0.
  int windowOf(int viewId);

  /// Puts a drop view over the Flutter view [viewId] of [window], whose calls carry [key]; a `mac` attach value.
  int attach(int window, int viewId, int key);

  /// Takes the drop view away.
  void detach(int window, int viewId);

  /// What the pasteboard holds; the payload of a picture only when there is no text or [withText].
  MacPasteboardContents read({required bool withText});

  /// Makes a PNG of a TIFF, or null; it runs in another isolate, so it holds nothing of this one.
  Uint8List? Function(Uint8List tiff) get pngOfTiff;
}

/// The paths in [bytes]: UTF-8, each ended by a zero byte.
List<String> macPathsOf(Uint8List bytes) {
  final paths = <String>[];
  var start = 0;
  for (var at = 0; at < bytes.length; at++) {
    if (bytes[at] != 0) continue;
    if (at > start) {
      paths.add(utf8.decode(Uint8List.sublistView(bytes, start, at)));
    }
    start = at + 1;
  }
  return paths;
}

/// The drop views of a macOS app, one for each window that has an area.
final class MacDropSystem implements DropSystem {
  MacDropSystem(
    this.calls, {
    double Function(int viewId)? ratioOf,
    void Function(String message)? say,
  }) : _ratioOf = ratioOf ?? _viewRatio,
       _say = say ?? debugPrint;

  final MacFilesCalls calls;
  final double Function(int viewId) _ratioOf;
  final void Function(String message) _say;
  bool _toldPromises = false;

  final _views = <int, int>{};
  final _keys = <int, int>{};
  final _sinks = <int, DropSink>{};
  var _next = 1;

  static double _viewRatio(int viewId) =>
      PlatformDispatcher.instance.view(id: viewId)?.devicePixelRatio ?? 1;

  /// The key of [window]'s drop view, while it has one.
  @visibleForTesting
  int? keyOf(int window) => _keys[window];

  @override
  int windowOf(int viewId) {
    if (!calls.ready) return 0;
    final window = calls.windowOf(viewId);
    if (window != 0) _views[window] = viewId;
    return window;
  }

  @override
  bool onWindowThread(int window) => calls.onMainThread;

  @override
  int register(int window, DropSink sink) {
    final key = _next++;
    _keys[window] = key;
    _sinks[key] = sink;
    final answer = calls.attach(window, _views[window]!, key);
    if (answer == macAttached) return 0;
    _keys.remove(window);
    _sinks.remove(key);
    return answer == macTaken ? dragDropAlreadyRegistered : -answer;
  }

  @override
  String failure(int result) =>
      'caney\'s macOS plug-in found no Flutter view in the window';

  // The key goes first: the view taken away may tell nothing more.
  @override
  void revoke(int window) {
    final key = _keys.remove(window);
    if (key == null) return;
    _sinks.remove(key);
    calls.detach(window, _views[window]!);
  }

  @override
  Offset toView(int window, int x, int y) {
    final ratio = _ratioOf(_views[window] ?? 0);
    return Offset(x / ratio, y / ratio);
  }

  /// A drop view's call: [kind] is a [MacDragCall] index, ([x], [y]) the point in physical pixels from the view's top left,
  /// [allowed] the source's `DROPEFFECT` bits, [carries] a `macCarries` value, and [paths] reads the paths at a drop. The effect.
  int call(
    int key,
    int kind,
    int x,
    int y,
    int allowed,
    int carries,
    List<String> Function() paths,
  ) {
    final sink = _sinks[key];
    if (sink == null) return dropEffectNone;
    final data = _Data(carries == macCarriesFiles, paths);
    switch (MacDragCall.values[kind]) {
      case MacDragCall.enter:
        if (carries == macCarriesPromises && !_toldPromises) {
          _toldPromises = true;
          _say(
            'caney: files only promised by their source (Mail, Photos, a picture from a browser) are not taken: a drop '
            'gives files that have a path.',
          );
        }
        return sink.enter(data, x, y, allowed);
      case MacDragCall.over:
        return sink.over(x, y, allowed);
      case MacDragCall.leave:
        sink.leave();
        return dropEffectNone;
      case MacDragCall.drop:
        return sink.drop(data, x, y, allowed);
      case MacDragCall.closing:
        _sinks.remove(key);
        _keys.removeWhere((_, held) => held == key);
        sink.closing();
        return dropEffectNone;
    }
  }
}

final class _Data implements DropData {
  _Data(this.hasFiles, this._paths);

  @override
  final bool hasFiles;
  final List<String> Function() _paths;

  @override
  List<String> get paths => hasFiles ? _paths() : const [];
}

/// Reads the pasteboard for a paste: files with their paths, else a PNG, else a TIFF made into a PNG when it is read.
final class MacPasteboard implements ClipboardReader {
  MacPasteboard(this.calls, {this.filesOf = desktopFilesOf});

  final MacFilesCalls calls;
  final List<WindowFile> Function(List<String> paths) filesOf;

  @override
  ClipContents? read({required bool withText}) {
    if (!calls.ready) return null;
    final found = calls.read(withText: withText);
    switch (found.kind) {
      case macPastePaths:
        final paths = macPathsOf(found.payload);
        final hasText =
            found.text.isNotEmpty && !textNamesFiles(found.text, paths);
        return (
          hasText: hasText,
          hasFiles: paths.isNotEmpty,
          files: paths.isEmpty || (hasText && !withText)
              ? const []
              : filesOf(paths),
        );
      case macPastePng || macPasteTiff:
        final picture = found.payload;
        return (
          hasText: found.hasText,
          hasFiles: true,
          files: picture.isEmpty
              ? const []
              : [
                  found.kind == macPastePng
                      ? PastedPicture.png(picture)
                      : PastedPicture.converted(picture, calls.pngOfTiff),
                ],
        );
      default:
        return (hasText: found.hasText, hasFiles: false, files: const []);
    }
  }
}
