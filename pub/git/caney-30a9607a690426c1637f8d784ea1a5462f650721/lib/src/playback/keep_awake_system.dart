import 'package:flutter/foundation.dart';

/// One hold on the system, from [AwakeSystem.grip].
abstract interface class AwakeGrip {
  /// Lets it go; called once.
  void release();
}

/// A system's way to keep the screen on.
abstract interface class AwakeSystem {
  /// Whether there is a way.
  bool get available;

  /// Asks for the screen to stay on because of [why]. [tell] is called with whether it does, each time that changes, at once or
  /// later; a refusal may say nothing.
  AwakeGrip grip(String why, ValueChanged<bool> tell);
}

/// [text] in at most [units] UTF-16 code units, never with half of a surrogate pair.
String cutTo(String text, int units) {
  if (text.length <= units) return text;
  final split = text.codeUnitAt(units - 1) & 0xFC00 == 0xD800;
  return text.substring(0, split ? units - 1 : units);
}

/// Where there is no way.
final class NoAwake implements AwakeSystem, AwakeGrip {
  const NoAwake();

  @override
  bool get available => false;

  @override
  AwakeGrip grip(String why, ValueChanged<bool> tell) => this;

  @override
  void release() {}
}

/// Stands in for the platform's way in tests; null is the platform's own.
AwakeSystem? debugAwakeSystem;
