import 'package:flutter/foundation.dart';

/// What the system says of keys that are to work in every program.
enum AnywhereKeyState {
  /// They work.
  on,

  /// Another program has them. They are asked for again every half minute.
  taken,

  /// The system asks the person about them (Wayland).
  waiting,

  /// The person said no, or the desktop gave them no keys. It is not asked again before the app starts anew.
  refused,

  /// Not keys to take from every other program ([AnywhereKeys] says which), or not to be typed on this keyboard.
  unusable,

  /// No such thing here: a page, a phone, a desktop that has none, `flutter test` without a `TestAnywhereKeys`.
  notHere,
}

/// One shortcut's keys in every program, as the system has them now.
@immutable
final class AnywhereKey {
  const AnywhereKey(this.state, {this.chosen});

  final AnywhereKeyState state;

  /// The keys in the system's own words, where the person or the desktop chose them and not the app: they may be others than were asked for.
  final String? chosen;

  @override
  bool operator ==(Object other) =>
      other is AnywhereKey && other.state == state && other.chosen == chosen;

  @override
  int get hashCode => Object.hash(state, chosen);

  @override
  String toString() =>
      'AnywhereKey(${state.name}${chosen == null ? '' : ', chosen: $chosen'})';
}

/// What the system said of each shortcut by its id: kept here for the settings, which know nothing of systems.
final anywhereStates = ValueNotifier<Map<String, AnywhereKey>>(const {});

/// While the person presses keys to choose them: a key that works everywhere comes here then as its chord text, and does nothing else. No
/// window of the app is told of its press.
ValueChanged<String>? anywhereRecorder;
