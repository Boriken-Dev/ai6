import 'dart:io' show Platform;
import 'dart:ui' show Offset, VoidCallback;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart' show KeyEvent;

import 'clipboard.dart';
import 'win32_files.dart';
import 'window_file.dart';
import 'windows_hub.dart';

// Windows takes drops and pastes through OLE and the clipboard; macOS, Linux and the phones hear nothing here.

WindowsFiles? _files;
bool _chosen = false;

WindowsFiles? get _windows {
  if (!_chosen) {
    _chosen = true;
    if (Platform.isWindows) {
      _files = WindowsFiles(
        drops: Win32DropSystem(),
        clipboard: ClipboardFormats(Win32ClipboardCalls()),
      );
    }
  }
  return _files;
}

/// Puts [files] in place of the platform's drops and pastes; null goes back to the platform's.
@visibleForTesting
set windowsFilesForTesting(WindowsFiles? files) {
  _files = files;
  _chosen = files != null;
}

/// Hears the files dropped on the window the view [viewId] is drawn in. [hit] says where on the hit-test path the area is at a
/// point of the view's own coordinates, or null when it is not on it.
VoidCallback listenFileDrops(
  int? viewId, {
  required int? Function(Offset where) hit,
  required void Function(List<WindowFile> files) onFiles,
  required void Function(bool over) onOver,
}) =>
    _windows?.listenDrops(viewId, hit: hit, onFiles: onFiles, onOver: onOver) ??
    () {};

/// Takes part in the paste keys while [focused] says the area has the focus; of the areas that do, the one with the greatest
/// [depth] gets the files.
VoidCallback listenFilePastes(
  int? viewId, {
  required bool Function() focused,
  required int Function() depth,
  required bool alsoWithText,
  required void Function(List<WindowFile> files) onFiles,
}) =>
    _windows?.listenPastes(
      focused: focused,
      depth: depth,
      alsoWithText: alsoWithText,
      onFiles: onFiles,
    ) ??
    () {};

/// Whether the key [event] is a paste whose files an area took, so the field does not get it.
bool takeFilePasteKey(KeyEvent event) => _windows?.takePasteKey(event) ?? false;
