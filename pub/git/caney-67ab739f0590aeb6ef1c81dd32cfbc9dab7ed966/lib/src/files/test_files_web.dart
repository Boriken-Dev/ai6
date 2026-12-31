import 'dart:typed_data';
import 'dart:ui' show Offset;

import 'clipboard_types.dart';
import 'test_clipboard.dart';
import 'window_file.dart';

/// Drops and pastes on a desktop for an app's widget tests; a browser delivers them through its document, so in a browser this
/// throws an [UnsupportedError] as it is made.
final class TestDesktopFiles {
  TestDesktopFiles({
    List<WindowFile> Function(List<String> paths)? filesOf,
    this.answersLate = false,
    this.clipboardLike = TestClipboard.windowsOrLinux,
    this.pickersGivePaths = true,
  }) {
    throw UnsupportedError(
      'TestDesktopFiles is for tests off the web: a browser gives drops and pastes through its document',
    );
  }

  final bool answersLate;
  final TestClipboard clipboardLike;
  final bool pickersGivePaths;
  List<String> get said => const [];
  bool listening({int? viewId}) => false;
  bool over(
    List<String> paths,
    Offset where, {
    int? viewId,
    bool copyAllowed = true,
  }) => false;
  void leave({int? viewId}) {}
  bool drop(
    List<String> paths,
    Offset where, {
    int? viewId,
    bool copyAllowed = true,
  }) => false;
  void copy({
    List<String> paths = const [],
    Uint8List? picture,
    String? text,
    String? html,
    bool isPrivate = false,
  }) {}
  ClipboardOffer? get written => null;
  set clipboardHeld(bool held) {}
  void answer() {}
  int get clipboardReads => 0;
  void dispose() {}
}
