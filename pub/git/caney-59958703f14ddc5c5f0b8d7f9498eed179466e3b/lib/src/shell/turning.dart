// What `Steering.automatic` is at this moment, said by the keys and the pointer: one answer for every scope that said it,
// as one person steers them all. caney's own: no library exports it.
import 'package:flutter/gestures.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'arrow_keys.dart';
import 'edges.dart';
import 'focus_mark.dart';
import 'reach.dart';

/// True from a remote's or a pad's key until a mouse moves or a pointer comes down.
final turnedToArrows = ValueNotifier(false);

/// A finger or a stylus is what turned it back.
bool turnedByTouch = false;

int _following = 0;

/// The key whose press turned it, and does nothing else until it comes up.
PhysicalKeyboardKey? _taken;

/// Listens while a scope asks, from the first to the last of them.
void followSteering() {
  if (_following++ > 0) return;
  watchFocus();
  FocusManager.instance.addEarlyKeyEventHandler(_key);
  GestureBinding.instance.pointerRouter.addGlobalRoute(_pointer);
}

void unfollowSteering() {
  if (--_following > 0) return;
  FocusManager.instance.removeEarlyKeyEventHandler(_key);
  GestureBinding.instance.pointerRouter.removeGlobalRoute(_pointer);
  // The next scope begins as a pointer, without telling what is being taken away.
  turnedByTouch = false;
  _taken = null;
  if (!turnedToArrows.value) return;
  WidgetsBinding.instance.addPostFrameCallback((_) {
    if (_following > 0) return;
    turnedToArrows.value = false;
    ArrowKeysState.unlight();
  });
}

void _pointer(PointerEvent event) {
  if (!turnedToArrows.value) return;
  final moved = event is PointerHoverEvent && event.delta != Offset.zero;
  if (!moved && event is! PointerDownEvent) return;
  turnedByTouch = isTouch(event.kind);
  turnedToArrows.value = false;
  ArrowKeysState.unlight();
}

KeyEventResult _key(KeyEvent event) {
  if (event.physicalKey == _taken) {
    if (event is! KeyDownEvent) {
      if (event is KeyUpEvent) _taken = null;
      return KeyEventResult.handled;
    }
    _taken = null;
  }
  if (turnedToArrows.value || event is! KeyDownEvent) {
    return KeyEventResult.ignored;
  }
  final key = event.logicalKey;
  final direction = switch (key) {
    LogicalKeyboardKey.arrowUp => TraversalDirection.up,
    LogicalKeyboardKey.arrowDown => TraversalDirection.down,
    LogicalKeyboardKey.arrowLeft => TraversalDirection.left,
    LogicalKeyboardKey.arrowRight => TraversalDirection.right,
    _ => null,
  };
  final ok =
      key == LogicalKeyboardKey.select || key == LogicalKeyboardKey.gameButtonA;
  final pad =
      key.keyId >= LogicalKeyboardKey.gameButton1.keyId &&
      key.keyId <= LogicalKeyboardKey.gameButtonZ.keyId;
  if (direction == null && !ok && !pad) return KeyEventResult.ignored;
  final keys = HardwareKeyboard.instance;
  if (keys.isShiftPressed ||
      keys.isControlPressed ||
      keys.isMetaPressed ||
      keys.isAltPressed) {
    return KeyEventResult.ignored;
  }
  final at = FocusManager.instance.primaryFocus;
  final context = at?.context;
  final scope = context?.findAncestorWidgetOfExactType<ShellReachScope>();
  if (scope == null
      ? at is! FocusScopeNode
      : scope.reach.steering != Steering.automatic) {
    return KeyEventResult.ignored;
  }
  if (fieldOf(at) != null || ArrowKeysState.hasOwnKeys(at)) {
    return KeyEventResult.ignored;
  }
  if (direction != null && context != null && _bindsArrow(context, event)) {
    return KeyEventResult.ignored;
  }
  turnedByTouch = false;
  turnedToArrows.value = true;
  ArrowKeysState.light();
  // Another button of a pad has its own use, as Back has.
  if (direction == null && !ok) return KeyEventResult.ignored;
  // Where nothing has the focus, an arrow comes to something, once the scope below is one of arrows.
  if (direction != null && !ArrowKeysState.isSeen(at)) {
    SchedulerBinding.instance.addPostFrameCallback((_) {
      final from = FocusManager.instance.primaryFocus?.context;
      if (from != null && from.mounted) ArrowKeys.of(from)?.go(direction);
    });
  }
  _taken = event.physicalKey;
  ArrowKeysState.takeFirst(event.physicalKey);
  return KeyEventResult.handled;
}

bool _bindsArrow(BuildContext context, KeyEvent event) {
  var bound = false;
  context.visitAncestorElements((ancestor) {
    final widget = ancestor.widget;
    if (widget is ArrowKeys) return false;
    if (widget is CallbackShortcuts) {
      bound = widget.bindings.keys.any(
        (key) => key.accepts(event, HardwareKeyboard.instance),
      );
    }
    return !bound;
  });
  return bound;
}
