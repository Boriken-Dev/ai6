import 'dart:ui' show Offset, VoidCallback;

import 'window_file.dart';

/// Only a browser delivers a drop through its document; nothing listens here.
VoidCallback listenFileDrops(
  int? viewId, {
  required int? Function(Offset where) hit,
  required void Function(List<WindowFile> files) onFiles,
  required void Function(bool over) onOver,
}) => () {};

/// Only a browser delivers a paste through its document; nothing listens here.
VoidCallback listenFilePastes(
  int? viewId, {
  required bool Function() focused,
  required int Function() depth,
  required bool alsoWithText,
  required void Function(List<WindowFile> files) onFiles,
}) => () {};
