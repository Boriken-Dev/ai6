import 'package:file_selector/file_selector.dart' show XFile;
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart'
    show FocusManager, KeyEventResult, SingleActivator;

import 'desktop_file.dart';
import 'rules.dart';
import 'window_file.dart';

/// `DROPEFFECT_NONE` and `DROPEFFECT_COPY`.
const dropEffectNone = 0, dropEffectCopy = 1;

/// `DRAGDROP_E_ALREADYREGISTERED`, as the signed 32-bit HRESULT the call returns.
const dragDropAlreadyRegistered = 0x80040101 - 0x100000000;

/// What a drag carries, read while the system's call lasts.
abstract interface class DropData {
  /// Whether it holds files with a path (`CF_HDROP` on Windows, file URLs on macOS).
  bool get hasFiles;

  /// Their paths, in order.
  List<String> get paths;
}

/// What the system calls for one registered window: on Windows the methods of `IDropTarget`, on macOS those of a drop view. Points
/// are in physical pixels (of the screen on Windows, of the view on macOS) and effects are `DROPEFFECT` bits. What throws is
/// reported by the caller and becomes an error for the system.
abstract interface class DropSink {
  int enter(DropData data, int x, int y, int allowed);
  int over(int x, int y, int allowed);
  void leave();
  int drop(DropData data, int x, int y, int allowed);

  /// The window is being destroyed or closed; the system has let go of it already.
  void closing();
}

/// The calls the drops make: Win32's or caney's macOS plug-in's over `dart:ffi`, and stand-ins in tests.
abstract interface class DropSystem {
  /// The top-level window the view [viewId] is drawn in, or 0.
  int windowOf(int viewId);

  /// Whether the system's calls for [window] come to the thread this isolate runs on.
  bool onWindowThread(int window);

  /// Registers a target that calls [sink]: 0, [dragDropAlreadyRegistered] when another is there, or a negative code.
  int register(int window, DropSink sink);

  /// What a negative code of [register] means, for the developer.
  String failure(int result);

  /// Lets go of the target.
  void revoke(int window);

  /// The point of [window]'s view, in logical pixels, of the point ([x], [y]) in physical pixels.
  Offset toView(int window, int x, int y);
}

/// What the clipboard holds for a paste: whether it has text, and whether files or a picture, given in [files] when asked for.
typedef ClipContents = ({bool hasText, bool hasFiles, List<WindowFile> files});

/// Reads the clipboard for a paste.
abstract interface class ClipboardReader {
  /// What the clipboard holds, or null when another program holds it open. [files] is filled when there is no text, or [withText].
  ClipContents? read({required bool withText});
}

/// Reads a clipboard that answers later (Linux's): a paste key that may carry files is held while it is read, and given back to
/// the field when the paste is the field's.
abstract interface class LaterClipboardReader implements ClipboardReader {
  /// Whether the clipboard may hold files or a picture, as far as it said what it offers; false lets the key go on at once.
  bool get mayHoldFiles;

  /// What the clipboard holds, or null when it did not answer in time.
  Future<ClipContents?> readLater({required bool withText});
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
  VoidCallback Function(KeyEvent event) holdKey,
});

/// The files at [paths], each with its size read now.
List<WindowFile> desktopFilesOf(List<String> paths) => [
  for (final path in paths) DesktopFile(XFile(path)),
];

/// The paste keys of Windows and Linux: Ctrl+V and Shift+Insert.
const windowsPasteKeys = [
  SingleActivator(LogicalKeyboardKey.keyV, control: true),
  SingleActivator(LogicalKeyboardKey.insert, shift: true),
];

/// The paste key of macOS: Cmd+V (a Mac has no Insert key, and Flutter binds Shift+Insert to nothing there).
const macPasteKeys = [SingleActivator(LogicalKeyboardKey.keyV, meta: true)];

/// The drops and pastes of a desktop app: one drop target for each window that has an area, whoever asks, and the paste keys.
final class DesktopFiles {
  DesktopFiles({
    required this.drops,
    required this.clipboard,
    this.pasteKeys = windowsPasteKeys,
    void Function(String message)? say,
    List<WindowFile> Function(List<String> paths)? filesOf,
  }) : say = say ?? debugPrint,
       filesOf = filesOf ?? desktopFilesOf;

  final DropSystem drops;
  final ClipboardReader clipboard;

  /// The keys that paste.
  final List<SingleActivator> pasteKeys;

  /// Where a sentence for the developer goes, once for each thing it says.
  final void Function(String message) say;
  final List<WindowFile> Function(List<String> paths) filesOf;

  final _hubs = <int, _DropHub>{};
  final _pastes = <_PastePlace>[];
  final _told = <String>{};
  bool _reading = false;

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

  /// Registers the targets of the windows whose areas came before the system could take them (a plug-in that answers later).
  void retry() {
    for (final hub in _hubs.values.toList()) {
      hub.retry();
    }
  }

  /// Takes part in the paste keys while [focused]; see `listenFilePastes`.
  ///
  /// The keys are heard before the focus tree has them, so a field that handles a paste key itself gets it only when the paste
  /// is the field's; one handler is added for the first area and removed with the last.
  VoidCallback listenPastes({
    required bool Function() focused,
    required int Function() depth,
    required bool alsoWithText,
    required void Function(List<WindowFile> files) onFiles,
    required VoidCallback Function(KeyEvent event) holdKey,
  }) {
    final place = (
      focused: focused,
      depth: depth,
      alsoWithText: alsoWithText,
      onFiles: onFiles,
      holdKey: holdKey,
    );
    if (_pastes.isEmpty) {
      FocusManager.instance.addEarlyKeyEventHandler(_earlyKey);
    }
    _pastes.add(place);
    return () {
      if (_pastes.remove(place) && _pastes.isEmpty) {
        FocusManager.instance.removeEarlyKeyEventHandler(_earlyKey);
      }
    };
  }

  KeyEventResult _earlyKey(KeyEvent event) =>
      takePasteKey(event) ? KeyEventResult.handled : KeyEventResult.ignored;

  /// Whether the key [event] is a paste whose files the innermost focused area takes and that is kept from the field.
  bool takePasteKey(KeyEvent event) {
    if (event is! KeyDownEvent) return false;
    final keyboard = HardwareKeyboard.instance;
    if (!pasteKeys.any((keys) => keys.accepts(event, keyboard))) return false;
    _PastePlace? place;
    for (final candidate in _pastes.toList()) {
      if (!candidate.focused()) continue;
      if (place == null || candidate.depth() > place.depth()) place = candidate;
    }
    if (place == null) return false;
    if (clipboard case final LaterClipboardReader later) {
      if (_reading || !later.mayHoldFiles) return false;
      _reading = true;
      _pasteLater(later, place, place.holdKey(event));
      return true;
    }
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
    if (verdict.give && clip.files.isNotEmpty) {
      try {
        place.onFiles(clip.files);
      } catch (error, stack) {
        _report(error, stack, 'while giving pasted files to a FilePasteArea');
      }
    }
    return verdict.keepsFromField;
  }

  /// The files a paste would give now, for a paste button: what [clipboard] holds, by the paste's rules, with no key and whatever
  /// has the focus. Empty for none, for a clipboard another program holds or that did not answer in time, and for one whose read
  /// failed, which is reported as a paste's is.
  Future<List<WindowFile>> readFiles({required bool alsoWithText}) async {
    ClipContents? clip;
    try {
      clip = switch (clipboard) {
        final LaterClipboardReader later => await later.readLater(
          withText: alsoWithText,
        ),
        final reader => reader.read(withText: alsoWithText),
      };
    } catch (error, stack) {
      _report(error, stack, 'while reading the clipboard for its files');
      return const [];
    }
    if (clip == null) return const [];
    final verdict = pasteVerdict(
      hasFiles: clip.hasFiles,
      hasText: clip.hasText,
      alsoWithText: alsoWithText,
    );
    return verdict.give ? clip.files : const [];
  }

  // The key was held: the files go to the area, or the field pastes as the key would have made it.
  Future<void> _pasteLater(
    LaterClipboardReader later,
    _PastePlace place,
    VoidCallback toField,
  ) async {
    ClipContents? clip;
    try {
      clip = await later.readLater(withText: place.alsoWithText);
    } catch (error, stack) {
      _report(error, stack, 'while reading the clipboard for a paste');
    } finally {
      _reading = false;
    }
    final verdict = clip == null
        ? (give: false, keepsFromField: false)
        : pasteVerdict(
            hasFiles: clip.hasFiles,
            hasText: clip.hasText,
            alsoWithText: place.alsoWithText,
          );
    if (verdict.give && clip!.files.isNotEmpty && _pastes.contains(place)) {
      try {
        place.onFiles(clip.files);
      } catch (error, stack) {
        _report(error, stack, 'while giving pasted files to a FilePasteArea');
      }
    }
    if (!verdict.keepsFromField) toField();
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

  final DesktopFiles owner;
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

  void retry() {
    if (places.isNotEmpty && !_registered && !_closed) _attach();
  }

  void _attach() {
    final drops = owner.drops;
    final window = drops.windowOf(viewId);
    if (window == 0) return;
    if (!drops.onWindowThread(window)) {
      owner._tellOnce(
        'thread',
        'caney: files dropped on a window are not taken: Flutter runs Dart on another thread than the window\'s, where the '
            'system would call (see caney\'s lib/src/files/AGENTS.md).',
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
        'caney: files dropped on the window of view $viewId are not taken: ${drops.failure(result)}.',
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
      try {
        taker.onFiles(owner.filesOf(paths));
      } catch (error, stack) {
        _report(error, stack, 'while giving dropped files to a FileDropArea');
      }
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
