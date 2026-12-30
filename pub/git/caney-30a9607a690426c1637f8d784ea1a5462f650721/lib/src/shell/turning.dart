// What `Steering.automatic` is at this moment, said by the keys and the pointer: one answer for every scope that said it,
// as one person steers them all. caney's own: no library exports it.
import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'arrow_keys.dart';
import 'edges.dart';
import 'focus_mark.dart';
import 'key_claims.dart';
import 'reach.dart';

/// True from a remote's or a pad's key until a mouse moves or a pointer comes down.
final turnedToArrows = ValueNotifier(false);

/// A finger or a stylus is what turned it back.
bool turnedByTouch = false;

int _following = 0;
int _pointerEvents = 0;

/// The key whose press turned it, and does nothing else until it comes up.
PhysicalKeyboardKey? _taken;

/// The keys of a remote, of those Flutter names, each taken for one's wherever it is pressed: on Android a keyboard can
/// type `select` (its number pad's 5 with Num Lock off) and `settings` (its settings key); a mouse or a touch ends that.
/// Play, pause and the volume are on keyboards too, so they are not here.
final _remoteOnly = <LogicalKeyboardKey>{
  LogicalKeyboardKey.select,
  LogicalKeyboardKey.channelUp,
  LogicalKeyboardKey.channelDown,
  LogicalKeyboardKey.nextFavoriteChannel,
  LogicalKeyboardKey.mediaLast,
  LogicalKeyboardKey.guide,
  LogicalKeyboardKey.guideNextDay,
  LogicalKeyboardKey.guidePreviousDay,
  LogicalKeyboardKey.info,
  LogicalKeyboardKey.settings,
  LogicalKeyboardKey.listProgram,
  LogicalKeyboardKey.liveContent,
  LogicalKeyboardKey.onDemand,
  LogicalKeyboardKey.instantReplay,
  LogicalKeyboardKey.dvr,
  LogicalKeyboardKey.teletext,
  LogicalKeyboardKey.subtitle,
  LogicalKeyboardKey.closedCaptionToggle,
  LogicalKeyboardKey.mediaAudioTrack,
  LogicalKeyboardKey.mediaTopMenu,
  LogicalKeyboardKey.scanChannelsToggle,
  LogicalKeyboardKey.pInPToggle,
  LogicalKeyboardKey.pInPUp,
  LogicalKeyboardKey.pInPDown,
  LogicalKeyboardKey.pInPMove,
  LogicalKeyboardKey.navigatePrevious,
  LogicalKeyboardKey.navigateNext,
  LogicalKeyboardKey.navigateIn,
  LogicalKeyboardKey.navigateOut,
  LogicalKeyboardKey.colorF0Red,
  LogicalKeyboardKey.colorF1Green,
  LogicalKeyboardKey.colorF2Yellow,
  LogicalKeyboardKey.colorF3Blue,
  LogicalKeyboardKey.colorF4Grey,
  LogicalKeyboardKey.colorF5Brown,
  LogicalKeyboardKey.favoriteClear0,
  LogicalKeyboardKey.favoriteClear1,
  LogicalKeyboardKey.favoriteClear2,
  LogicalKeyboardKey.favoriteClear3,
  LogicalKeyboardKey.favoriteRecall0,
  LogicalKeyboardKey.favoriteRecall1,
  LogicalKeyboardKey.favoriteRecall2,
  LogicalKeyboardKey.favoriteRecall3,
  LogicalKeyboardKey.favoriteStore0,
  LogicalKeyboardKey.favoriteStore1,
  LogicalKeyboardKey.favoriteStore2,
  LogicalKeyboardKey.favoriteStore3,
  LogicalKeyboardKey.stbInput,
  LogicalKeyboardKey.stbPower,
  LogicalKeyboardKey.avrInput,
  LogicalKeyboardKey.avrPower,
  LogicalKeyboardKey.tv,
  LogicalKeyboardKey.tv3DMode,
  LogicalKeyboardKey.tvAntennaCable,
  LogicalKeyboardKey.tvAudioDescription,
  LogicalKeyboardKey.tvAudioDescriptionMixDown,
  LogicalKeyboardKey.tvAudioDescriptionMixUp,
  LogicalKeyboardKey.tvContentsMenu,
  LogicalKeyboardKey.tvDataService,
  LogicalKeyboardKey.tvInput,
  LogicalKeyboardKey.tvInputComponent1,
  LogicalKeyboardKey.tvInputComponent2,
  LogicalKeyboardKey.tvInputComposite1,
  LogicalKeyboardKey.tvInputComposite2,
  LogicalKeyboardKey.tvInputHDMI1,
  LogicalKeyboardKey.tvInputHDMI2,
  LogicalKeyboardKey.tvInputHDMI3,
  LogicalKeyboardKey.tvInputHDMI4,
  LogicalKeyboardKey.tvInputVGA1,
  LogicalKeyboardKey.tvMediaContext,
  LogicalKeyboardKey.tvNetwork,
  LogicalKeyboardKey.tvNumberEntry,
  LogicalKeyboardKey.tvPower,
  LogicalKeyboardKey.tvRadioService,
  LogicalKeyboardKey.tvSatellite,
  LogicalKeyboardKey.tvSatelliteBS,
  LogicalKeyboardKey.tvSatelliteCS,
  LogicalKeyboardKey.tvSatelliteToggle,
  LogicalKeyboardKey.tvTerrestrialAnalog,
  LogicalKeyboardKey.tvTerrestrialDigital,
  LogicalKeyboardKey.tvTimer,
};

/// Listens while a scope asks, from the first to the last of them.
void followSteering() {
  if (_following++ > 0) return;
  watchFocus();
  forgetAsAppReturns(_forgetTaken);
  FocusManager.instance.addEarlyKeyEventHandler(_key);
  GestureBinding.instance.pointerRouter.addGlobalRoute(_pointer);
}

void unfollowSteering() {
  if (--_following > 0) return;
  FocusManager.instance.removeEarlyKeyEventHandler(_key);
  GestureBinding.instance.pointerRouter.removeGlobalRoute(_pointer);
  // The next scope begins as a pointer, without telling what is being taken away.
  turnedByTouch = false;
  _forgetTaken();
  forgetLeftOk();
  if (!turnedToArrows.value) return;
  WidgetsBinding.instance.addPostFrameCallback((_) {
    if (_following > 0) return;
    turnedToArrows.value = false;
    ArrowKeysState.unlight();
  });
}

void _forgetTaken() => _taken = null;

void _pointer(PointerEvent event) {
  final moved = event is PointerHoverEvent && event.delta != Offset.zero;
  if (!moved && event is! PointerDownEvent) return;
  _pointerEvents++;
  if (!turnedToArrows.value) return;
  turnedByTouch = isTouch(event.kind);
  turnedToArrows.value = false;
  ArrowKeysState.unlight();
}

/// Turns `Steering.automatic` to arrows and marks what has the focus.
void turnToArrows() {
  if (_following == 0 || turnedToArrows.value) return;
  turnedByTouch = false;
  turnedToArrows.value = true;
  ArrowKeysState.light();
  focusKeyed();
}

/// Turns `Steering.automatic` to arrows when an unmodified arrow of `ShortcutTable.handler` moved the focus.
void noteHandledArrow(FocusNode node, FocusNode before, KeyEvent event) {
  if (_following == 0 || turnedToArrows.value) return;
  if (directionOf(event.logicalKey) == null || modifierHeld) return;
  final at = before is FocusScopeNode ? node : before;
  final context = at.context;
  if (context == null ||
      !context.mounted ||
      context
              .findAncestorWidgetOfExactType<ShellReachScope>()
              ?.reach
              .steering !=
          Steering.automatic) {
    return;
  }
  bool moved() {
    final after = ArrowKeysState.nextFocus();
    return after != before && after is! FocusScopeNode;
  }

  if (moved()) {
    turnToArrows();
    return;
  }
  // An action that opens a dialog or rebuilds moves the focus in the frame, after its own post-frame autofocus.
  final mark = _pointerEvents;
  WidgetsBinding.instance
    ..addPostFrameCallback((_) {
      scheduleMicrotask(() {
        if (_pointerEvents == mark && moved()) turnToArrows();
      });
    })
    // A frame now, so that a move made later is not taken for the arrow's.
    ..ensureVisualUpdate();
}

KeyEventResult _key(KeyEvent event) {
  if (event.physicalKey == _taken) {
    if (event is! KeyDownEvent) {
      if (event is KeyUpEvent) _taken = null;
      return KeyEventResult.handled;
    }
    _taken = null;
  }
  if (isRestOfLeftOk(event)) return KeyEventResult.handled;
  if (event is! KeyDownEvent) return KeyEventResult.ignored;
  final key = event.logicalKey;
  final direction = directionOf(key);
  final ok =
      key == LogicalKeyboardKey.select || key == LogicalKeyboardKey.gameButtonA;
  final remote =
      _remoteOnly.contains(key) ||
      key.keyId >= LogicalKeyboardKey.gameButton1.keyId &&
          key.keyId <= LogicalKeyboardKey.gameButtonZ.keyId;
  if (direction == null && !remote || modifierHeld) {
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
  // What the app or a terminal has a use for. A keyboard has arrows too, so one there says nothing.
  final theirs = fieldOf(at) != null || ArrowKeysState.hasOwnKeys(at);
  if (theirs) {
    if (!remote) return KeyEventResult.ignored;
    leaveOk(event);
  }
  if (turnedToArrows.value) return KeyEventResult.ignored;
  if (direction != null && context != null && _bindsArrow(context, event)) {
    return KeyEventResult.ignored;
  }
  turnedByTouch = false;
  turnedToArrows.value = true;
  ArrowKeysState.light();
  // It is left to what has a use for it, and another button of a pad or a remote keeps its use, as Back has.
  if (theirs || direction == null && !ok) return KeyEventResult.ignored;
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
    // A handler of `ShortcutTable.handler`, given to a `Focus` as it is.
    if (widget is Focus && widget.onKeyEvent != null) {
      bound = handlerAnswers[widget.onKeyEvent!]?.call(event) ?? false;
    }
    return !bound;
  });
  return bound;
}
