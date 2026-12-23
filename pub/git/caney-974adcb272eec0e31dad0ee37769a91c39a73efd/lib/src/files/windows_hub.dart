import 'package:file_selector/file_selector.dart' show XFile;
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart' show SingleActivator;

import 'desktop_file.dart';
import 'rules.dart';
import 'window_file.dart';

/// `DROPEFFECT_NONE` and `DROPEFFECT_COPY`.
const dropEffectNone = 0, dropEffectCopy = 1;

/// `DRAGDROP_E_ALREADYREGISTERED`, as the signed 32-bit HRESULT the call returns.
const dragDropAlreadyRegistered = 0x80040101 - 0x100000000;

/// What a drag carries, read while OLE's call lasts.
abstract interface class DropData {
  /// Whether it holds files with a path (`CF_HDROP`).
  bool get hasFiles;

  /// Their paths, in order.
  List<String> get paths;
}

/// What OLE calls for one registered window: the methods of `IDropTarget`, with points on the screen in physical pixels and effects
/// as `DROPEFFECT` bits. What throws is reported by the caller and becomes an error code for OLE.
abstract interface class DropSink {
  int enter(DropData data, int x, int y, int allowed);
  int over(int x, int y, int allowed);
  void leave();
  int drop(DropData data, int x, int y, int allowed);

  /// The window is being destroyed; the system has let go of it already.
  void closing();
}

/// The Win32 calls the drops make, one implementation over `dart:ffi` and stand-ins in tests.
abstract interface class DropSystem {
  /// The top-level window the view [viewId] is drawn in, or 0.
  int windowOf(int viewId);

  /// Whether OLE's calls for [window] come to the thread this isolate runs on.
  bool onWindowThread(int window);

  /// `RegisterDragDrop` of a target that calls [sink]; the HRESULT.
  int register(int window, DropSink sink);

  /// `RevokeDragDrop`, and the target let go.
  void revoke(int window);

  /// The point of [window]'s view, in logical pixels, of the screen point ([x], [y]) in physical pixels.
  Offset toView(int window, int x, int y);
}

/// What the clipboard holds for a paste: whether it has text, and whether files or a picture, given in [files] when asked for.
typedef ClipContents = ({bool hasText, bool hasFiles, List<WindowFile> files});

/// Reads the clipboard for a paste.
abstract interface class ClipboardReader {
  /// What the clipboard holds, or null when another program holds it open. [files] is filled when there is no text, or [withText].
  ClipContents? read({required bool withText});
}

typedef _DropPlace = ({
  int? Function(Offset where) hit,
  void Function(List<WindowFile> files) onFiles,
  void Function(bool over) onOver,
});

typedef _PastePlace = ({
  bool Function() focused,
  int Function() depth,
  bool alsoWithText,
  void Function(List<WindowFile> files) onFiles,
});

/// The files at [paths], each with its size read now.
List<WindowFile> desktopFilesOf(List<String> paths) => [
  for (final path in paths) DesktopFile(XFile(path)),
];

const _pasteKeys = [
  SingleActivator(LogicalKeyboardKey.keyV, control: true),
  SingleActivator(LogicalKeyboardKey.insert, shift: true),
];

/// The drops and pastes of a Windows app: one drop target for each window that has an area, whoever asks, and the paste keys.
final class WindowsFiles {
  WindowsFiles({
    required this.drops,
    required this.clipboard,
    void Function(String message)? say,
    List<WindowFile> Function(List<String> paths)? filesOf,
  }) : say = say ?? debugPrint,
       filesOf = filesOf ?? desktopFilesOf;

  final DropSystem drops;
  final ClipboardReader clipboard;

  /// Where a sentence for the developer goes, once for each thing it says.
  final void Function(String message) say;
  final List<WindowFile> Function(List<String> paths) filesOf;

  final _hubs = <int, _DropHub>{};
  final _pastes = <_PastePlace>[];
  final _told = <String>{};
  KeyEvent? _lastKey;
  bool _lastKept = false;

  void _tellOnce(String key, String message) {
    if (_told.add(key)) say(message);
  }

  /// Hears the files dropped on the window of the view [viewId]; see `listenFileDrops`.
  VoidCallback listenDrops(
    int? viewId, {
    required int? Function(Offset where) hit,
    required void Function(List<WindowFile> files) onFiles,
    required void Function(bool over) onOver,
  }) {
    if (viewId == null) return () {};
    final hub = _hubs.putIfAbsent(viewId, () => _DropHub(this, viewId));
    final place = (hit: hit, onFiles: onFiles, onOver: onOver);
    hub.add(place);
    return () {
      hub.remove(place);
      if (hub.places.isEmpty && identical(_hubs[viewId], hub)) {
        _hubs.remove(viewId);
      }
    };
  }

  /// Takes part in the paste keys while [focused]; see `listenFilePastes`.
  VoidCallback listenPastes({
    required bool Function() focused,
    required int Function() depth,
    required bool alsoWithText,
    required void Function(List<WindowFile> files) onFiles,
  }) {
    final place = (
      focused: focused,
      depth: depth,
      alsoWithText: alsoWithText,
      onFiles: onFiles,
    );
    _pastes.add(place);
    return () => _pastes.remove(place);
  }

  /// Whether the key [event], on its way up from the focus, is a paste whose files an area takes and that is kept from the field.
  ///
  /// Every area the key passes asks; the first decides for all, so the innermost focused area gets the files once.
  bool takePasteKey(KeyEvent event) {
    if (identical(event, _lastKey)) return _lastKept;
    _lastKey = event;
    _lastKept = false;
    if (event is! KeyDownEvent) return false;
    final keyboard = HardwareKeyboard.instance;
    if (!_pasteKeys.any((keys) => keys.accepts(event, keyboard))) return false;
    _PastePlace? place;
    for (final candidate in _pastes.toList()) {
      if (!candidate.focused()) continue;
      if (place == null || candidate.depth() > place.depth()) place = candidate;
    }
    if (place == null) return false;
    final ClipContents? clip;
    try {
      clip = clipboard.read(withText: place.alsoWithText);
    } catch (error, stack) {
      _report(error, stack, 'while reading the clipboard for a paste');
      return false;
    }
    if (clip == null) return false;
    final verdict = pasteVerdict(
      hasFiles: clip.hasFiles,
      hasText: clip.hasText,
      alsoWithText: place.alsoWithText,
    );
    _lastKept = verdict.keepsFromField;
    if (verdict.give && clip.files.isNotEmpty) {
      try {
        place.onFiles(clip.files);
      } catch (error, stack) {
        _report(error, stack, 'while giving pasted files to a FilePasteArea');
      }
    }
    return _lastKept;
  }
}

void _report(Object error, StackTrace stack, String what) {
  FlutterError.reportError(
    FlutterErrorDetails(
      exception: error,
      stack: stack,
      library: 'caney',
      context: ErrorDescription(what),
    ),
  );
}

/// The drop target of one window: registered while an area of its view is there, let go with the last one or as the window goes.
final class _DropHub implements DropSink {
  _DropHub(this.owner, this.viewId);

  final WindowsFiles owner;
  final int viewId;
  final places = <_DropPlace>[];
  int _window = 0;
  bool _registered = false;
  bool _closed = false;
  bool _hasFiles = false;
  _DropPlace? _current;

  void add(_DropPlace place) {
    places.add(place);
    if (!_registered && !_closed) _attach();
  }

  void remove(_DropPlace place) {
    places.remove(place);
    if (identical(_current, place)) _current = null;
    if (places.isEmpty && _registered) {
      _registered = false;
      _hasFiles = false;
      owner.drops.revoke(_window);
    }
  }

  void _attach() {
    final drops = owner.drops;
    final window = drops.windowOf(viewId);
    if (window == 0) return;
    if (!drops.onWindowThread(window)) {
      owner._tellOnce(
        'thread',
        'caney: files dropped on a window are not taken: Flutter runs Dart on another thread than the window\'s, where OLE '
            'would call (see "Files and links" in caney\'s AGENTS.md).',
      );
      return;
    }
    final result = drops.register(window, this);
    if (result == dragDropAlreadyRegistered) {
      owner._tellOnce(
        'taken $window',
        'caney: files dropped on the window of view $viewId are left to another drop target registered there (a plug-in).',
      );
      return;
    }
    if (result < 0) {
      owner._tellOnce(
        'failed $window',
        'caney: files dropped on the window of view $viewId are not taken: RegisterDragDrop failed with '
            '0x${(result & 0xFFFFFFFF).toRadixString(16)}.',
      );
      return;
    }
    _window = window;
    _registered = true;
  }

  _DropPlace? _taker(int x, int y) {
    final where = owner.drops.toView(_window, x, y);
    final candidates = places.toList();
    final at = innermostPlace([
      for (final place in candidates) place.hit(where),
    ]);
    return at == null ? null : candidates[at];
  }

  void _setOver(_DropPlace? place) {
    if (identical(_current, place)) return;
    final before = _current;
    _current = place;
    before?.onOver(false);
    place?.onOver(true);
  }

  int _track(int x, int y, int allowed) {
    if (!_hasFiles || allowed & dropEffectCopy == 0) {
      _setOver(null);
      return dropEffectNone;
    }
    final taker = _taker(x, y);
    _setOver(taker);
    return taker == null ? dropEffectNone : dropEffectCopy;
  }

  @override
  int enter(DropData data, int x, int y, int allowed) {
    _hasFiles = data.hasFiles;
    return _track(x, y, allowed);
  }

  @override
  int over(int x, int y, int allowed) => _track(x, y, allowed);

  @override
  void leave() {
    _hasFiles = false;
    _setOver(null);
  }

  @override
  int drop(DropData data, int x, int y, int allowed) {
    _hasFiles = false;
    try {
      if (!data.hasFiles || allowed & dropEffectCopy == 0) {
        return dropEffectNone;
      }
      final taker = _taker(x, y);
      if (taker == null) return dropEffectNone;
      final paths = data.paths;
      if (paths.isEmpty) return dropEffectNone;
      _setOver(null);
      taker.onFiles(owner.filesOf(paths));
      return dropEffectCopy;
    } finally {
      _setOver(null);
    }
  }

  @override
  void closing() {
    _registered = false;
    _closed = true;
    _hasFiles = false;
    _setOver(null);
  }
}
