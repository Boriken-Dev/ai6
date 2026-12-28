import 'dart:ui' show VoidCallback;

/// Off the web the framework hears of a composition itself.
VoidCallback holdCompositions(
  int? viewId, {
  required bool Function() focused,
  required void Function(bool composing) onComposing,
}) => () {};
