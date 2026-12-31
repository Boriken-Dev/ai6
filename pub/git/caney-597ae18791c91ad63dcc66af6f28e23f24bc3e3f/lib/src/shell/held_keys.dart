import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'key_claims.dart' show forgetAsAppReturns;

/// The keys that were down as a dialog came or went: what they repeat was meant for what was there before.
final _spent = <PhysicalKeyboardKey>{};

/// Stops the repeats of every key that is down now, until it is let go.
void spendHeldKeys() {
  final down = HardwareKeyboard.instance.physicalKeysPressed;
  if (down.isEmpty) return;
  _spent.addAll(down);
  forgetAsAppReturns(_spent.clear);
  FocusManager.instance
    ..removeEarlyKeyEventHandler(_rest)
    ..addEarlyKeyEventHandler(_rest);
}

KeyEventResult _rest(KeyEvent event) {
  if (!_spent.contains(event.physicalKey)) return KeyEventResult.ignored;
  if (event is KeyRepeatEvent) return KeyEventResult.handled;
  // Let go, or pressed anew after a release that was lost with the window's focus.
  _spent.remove(event.physicalKey);
  if (_spent.isEmpty) FocusManager.instance.removeEarlyKeyEventHandler(_rest);
  return KeyEventResult.ignored;
}
