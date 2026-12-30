import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart' show SingleActivator;

import '../shell/anywhere_key.dart';

/// One shortcut to ask a system for.
typedef AnywhereWish = ({
  String id,

  /// What it does, for a system that shows it to the person.
  String what,
  SingleActivator keys,
});

/// The keys of a system that work in every program.
abstract interface class AnywhereSystem {
  /// Has these and no others, and answers for each of them, within 10 seconds. Never called again before it has answered. [host] hears of what
  /// changes after.
  Future<Map<String, AnywhereKey>> set(
    List<AnywhereWish> wishes,
    AnywhereHost host,
  );

  /// Lets all go.
  Future<void> stop();
}

abstract interface class AnywhereHost {
  /// The person pressed [id]'s keys: once, however long they are held. [token] is Wayland's activation token.
  void pressed(String id, {String? token});

  void changed(String id, AnywhereKey key);
}

final _functionKey = RegExp(r'^F(\d+)$');

/// Whether other programs can do without [keys]. With Shift alone, or nothing, they are what a person types; with one other modifier a letter, a
/// digit or an editing key is a program's own (Ctrl+C, Alt+F4, Ctrl+Left). Tab, Escape and Ctrl+Alt+Delete are the system's. On a Mac Option
/// types characters, with Shift too.
bool canBeAnywhere(SingleActivator keys) {
  final key = keys.trigger;
  final held = [keys.control, keys.alt, keys.meta].where((held) => held).length;
  if (key == LogicalKeyboardKey.tab || key == LogicalKeyboardKey.escape) {
    return false;
  }
  if (key == LogicalKeyboardKey.delete && keys.control && keys.alt) {
    return false;
  }
  if (_functionKey.firstMatch(key.keyLabel) case final match?) {
    // No keyboard's F13 and up do anything by themselves.
    if (int.parse(match[1]!) > 12) return true;
    if (key == LogicalKeyboardKey.f4 && keys.alt) return false;
    return held > 0;
  }
  if (held == 0) return false;
  if (defaultTargetPlatform == TargetPlatform.macOS &&
      keys.alt &&
      held == 1 &&
      key != LogicalKeyboardKey.space) {
    return false;
  }
  return held > 1 ||
      keys.shift ||
      key == LogicalKeyboardKey.space ||
      key == LogicalKeyboardKey.backquote;
}
