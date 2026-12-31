import 'dart:io' show Platform;
import 'dart:ui' show Offset, VoidCallback;

import 'package:flutter/services.dart' show KeyEvent;

import 'clipboard.dart';
import 'clipboard_system.dart';
import 'desktop_hub.dart';
import 'linux_clipboard.dart';
import 'linux_files.dart';
import 'linux_gtk.dart';
import 'macos_clipboard.dart';
import 'macos_files.dart';
import 'macos_plugin.dart';
import 'win32_clipboard.dart';
import 'win32_files.dart';
import 'window_file.dart';

// Windows takes drops and pastes through OLE and the clipboard, macOS through caney's plug-in, Linux through GTK; the phones hear
// nothing here.

// `flutter test` sets it: a test takes nothing from the machine of whoever runs it.
final _inTest = Platform.environment.containsKey('FLUTTER_TEST');

DesktopFiles? _files;
bool _chosen = false;
final _gtk = LinuxGtkCalls();
final _mac = MacPluginCalls();

WholeClipboard _chooseClipboard() => WholeClipboard(
  _inTest
      ? const NoClipboard()
      : Platform.isWindows
      ? Win32Clipboard(Win32ClipboardCalls())
      : Platform.isLinux && LinuxGtkCalls.inApp
      ? LinuxWholeClipboard(_gtk)
      : Platform.isMacOS && MacPluginCalls.inApp
      ? MacClipboard(_mac)
      : const NoClipboard(),
  filesOf: desktopFilesOf,
);
final _clipboard = _chooseClipboard();

/// The clipboard put in place for a test, by `TestDesktopFiles`.
WholeClipboard? wholeClipboardForTesting;

/// The clipboard of every kind.
WholeClipboard get wholeClipboard => wholeClipboardForTesting ?? _clipboard;

DesktopFiles? get _windows {
  if (!_chosen) {
    _chosen = true;
    if (_inTest) {
      _files = null;
    } else if (Platform.isWindows) {
      _files = DesktopFiles(
        drops: Win32DropSystem(),
        clipboard: ClipboardFormats(Win32ClipboardCalls()),
      );
    } else if (Platform.isMacOS && MacPluginCalls.inApp) {
      _files = macDesktopFiles(_mac);
    } else if (Platform.isLinux && LinuxGtkCalls.inApp) {
      _files = DesktopFiles(
        drops: LinuxDropSystem(_gtk),
        clipboard: LinuxClipboard(_gtk),
      );
    }
  }
  return _files;
}

/// The drops and pastes of a macOS app over [calls]; their areas attach once the plug-in has answered.
DesktopFiles macDesktopFiles(MacPluginCalls calls) {
  final drops = MacDropSystem(calls);
  macDropReceiver = drops;
  final files = DesktopFiles(
    drops: drops,
    clipboard: MacPasteboard(calls),
    pasteKeys: macPasteKeys,
  );
  calls.load().then((loaded) {
    if (loaded && identical(macDropReceiver, drops)) files.retry();
  });
  return files;
}

/// Puts [files] in place of the platform's drops and pastes, for `TestDesktopFiles` and caney's tests; null goes back to the
/// platform's.
set desktopFilesForTesting(DesktopFiles? files) {
  _files = files;
  _chosen = files != null;
}

/// The drops and pastes put in place for a test.
DesktopFiles? get desktopFilesForTesting => _files;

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

/// The files a paste would give now; see `clipboardFiles`.
Future<List<WindowFile>> readClipboardFiles({required bool alsoWithText}) =>
    _windows?.readFiles(alsoWithText: alsoWithText) ?? Future.value(const []);

/// Takes part in the paste keys while [focused] says the area has the focus; of the areas that do, the one with the greatest
/// [depth] gets the files. [holdKey] is called as a key is held to read a clipboard that answers later, and gives what makes the
/// field paste as that key would have.
VoidCallback listenFilePastes(
  int? viewId, {
  required bool Function() focused,
  required int Function() depth,
  required bool alsoWithText,
  required void Function(List<WindowFile> files) onFiles,
  required VoidCallback Function(KeyEvent event) holdKey,
}) =>
    _windows?.listenPastes(
      focused: focused,
      depth: depth,
      alsoWithText: alsoWithText,
      onFiles: onFiles,
      holdKey: holdKey,
    ) ??
    () {};

/// Off the web a paste is a key, and the clipboard is read for it.
const pastesByEvent = false;

VoidCallback listenTextPastes(
  int? viewId, {
  required bool Function() focused,
  required void Function(String text) onText,
}) => () {};
