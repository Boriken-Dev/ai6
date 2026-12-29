// What caney keeps of the keys that are down: the presses whose repeats are a shortcut's, an OK left to the app, and
// which handler has a key. caney's own: no library exports it.
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

/// The keys whose press a shortcut without repeats took. Their repeats reach nothing: not a shortcut that the key is
/// with the modifiers held now, and not what the action gave the focus to.
final _spent = <PhysicalKeyboardKey>{};

/// The focus manager that asks [_repeatOfSpent].
FocusManager? _asked;

final _back = _Back();

/// The repeats of [key] reach nothing until it comes up.
void spendKey(PhysicalKeyboardKey key) {
  _spent.add(key);
  final manager = FocusManager.instance;
  if (identical(_asked, manager)) return;
  _asked = manager;
  manager.addEarlyKeyEventHandler(_repeatOfSpent);
  _watchApp();
}

/// What is forgotten as the app is back.
final _forgets = <VoidCallback>{_spent.clear, forgetLeftOk};

/// [forget] is called as the app is back: what is kept of a key that is down may have outlived it.
void forgetAsAppReturns(VoidCallback forget) {
  _forgets.add(forget);
  _watchApp();
}

void _watchApp() => WidgetsBinding.instance
  ..removeObserver(_back)
  ..addObserver(_back);

/// An OK left to the app or a terminal: its key-down, and what had the focus then.
(KeyEvent, FocusNode)? _left;

/// [down] is left to what has the focus, where it is a remote's or a pad's OK.
void leaveOk(KeyEvent down) {
  final key = down.logicalKey;
  final node = FocusManager.instance.primaryFocus;
  if (node == null ||
      key != LogicalKeyboardKey.select &&
          key != LogicalKeyboardKey.gameButtonA) {
    return;
  }
  _left = (down, node);
  _watchApp();
}

/// Whether [event] is the rest of such a press and the focus has left since: what the press opened, or wherever it
/// took the focus, hears none of it. Every early key handler is asked, so two may ask this of one event.
bool isRestOfLeftOk(KeyEvent event) {
  if (_left case (final down, final node)
      when event.physicalKey == down.physicalKey && !identical(event, down)) {
    if (event is! KeyRepeatEvent) _left = null;
    return event is! KeyDownEvent && FocusManager.instance.primaryFocus != node;
  }
  return false;
}

void forgetLeftOk() => _left = null;

/// [key] was not taken after all.
void unspendKey(PhysicalKeyboardKey key) => _spent.remove(key);

/// Every early key handler is asked, also after one has taken the key: one that acts on a repeat asks this first.
bool isSpentRepeat(KeyEvent event) =>
    event is KeyRepeatEvent && _spent.contains(event.physicalKey);

KeyEventResult _repeatOfSpent(KeyEvent event) {
  // A key that comes up, or goes down again after a key-up that was not heard, is spent no more.
  if (event is! KeyRepeatEvent) _spent.remove(event.physicalKey);
  return isSpentRepeat(event) ? KeyEventResult.handled : KeyEventResult.ignored;
}

/// A key let go in another program is not heard, and its next press may be told as a repeat. What is kept of one is
/// forgotten as the app is
/// back, not as it is left: a window of the app's own may be heard as the app left, with the key still held.
class _Back with WidgetsBindingObserver {
  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state != AppLifecycleState.resumed) return;
    for (final forget in _forgets) {
      forget();
    }
  }
}

/// Of each handler that `ShortcutTable.handler` made: whether it has an action for a key event.
final handlerAnswers = Expando<bool Function(KeyEvent)>();
