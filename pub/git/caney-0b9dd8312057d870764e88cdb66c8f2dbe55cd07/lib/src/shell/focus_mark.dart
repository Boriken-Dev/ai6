// When the focus is marked, and the ring that marks it: one rule for every piece and every steering. caney's own: no
// library exports it.
import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import 'reach.dart' show isOk, modifierKeys;

/// A widget that draws a mark by [focusMarked]: built again as that changes while the focus is in it, as Flutter's
/// buttons and switches are.
abstract interface class ShowsFocusMark {}

/// Counts as the mark comes or goes, for what builds less than a whole widget for it.
final focusMarkChanges = ValueNotifier(0);

/// Whether what has the focus is to be marked: while keys are in use, and not where a press or a hover brought the focus,
/// or it came to a touched screen, and no key has moved or found it since. What asks as it is built [ShowsFocusMark].
bool get focusMarked {
  watchFocus();
  _follow();
  return !_withheld &&
      FocusManager.instance.highlightMode == FocusHighlightMode.traditional;
}

/// The ring of what has the focus, [width] wide in [color], while it is [focusMarked]; null where none is drawn.
BorderSide? focusSide(
  Set<WidgetState> states,
  Color color,
  double width, {
  double strokeAlign = BorderSide.strokeAlignInside,
}) {
  watchFocus();
  return width > 0 && states.contains(WidgetState.focused) && focusMarked
      ? BorderSide(color: color, width: width, strokeAlign: strokeAlign)
      : null;
}

/// The focus colour for a ring on a ground that may be the accent itself, where that of text is taken.
Color focusOnAccent(LookTokens look) =>
    look.focus == look.accent ? look.text : look.focus;

/// The keys that move the focus, or that a person looks for it with, besides those that press it ([isOk]).
final _finding = <LogicalKeyboardKey>{
  LogicalKeyboardKey.tab,
  LogicalKeyboardKey.arrowUp,
  LogicalKeyboardKey.arrowDown,
  LogicalKeyboardKey.arrowLeft,
  LogicalKeyboardKey.arrowRight,
  LogicalKeyboardKey.home,
  LogicalKeyboardKey.end,
  LogicalKeyboardKey.pageUp,
  LogicalKeyboardKey.pageDown,
  LogicalKeyboardKey.space,
  LogicalKeyboardKey.escape,
  LogicalKeyboardKey.contextMenu,
};

bool isTouch(PointerDeviceKind kind) =>
    kind == PointerDeviceKind.touch ||
    kind == PointerDeviceKind.stylus ||
    kind == PointerDeviceKind.invertedStylus;

FocusManager? _watched;

/// What had the focus when [_withheld] was last decided.
FocusNode? _at;

/// No mark: after a touch, or for a focus that a pointer brought.
bool _withheld = false;

/// A press came after the last key.
bool _pointing = false;

/// A hover is being handled, and what it asks of the focus with it.
bool _hovering = false;

/// Starts to follow the person's keys and pointer, once: what takes a press has this asked before it.
void watchFocus() {
  final manager = FocusManager.instance;
  if (identical(manager, _watched)) return;
  // The binding and its router outlast a focus manager: a test has one manager after another.
  if (_watched == null) {
    GestureBinding.instance.pointerRouter.addGlobalRoute(_pointer);
  }
  _watched = manager
    ..addListener(_follow)
    ..addHighlightModeListener(_turns)
    ..addEarlyKeyEventHandler(_key);
  _at = null;
  _withheld = _pointing = _hovering = false;
}

/// A key has come: what it moves the focus to is a key's, as by an app's shortcut. One that [marks] has moved or found it.
void focusKeyed({bool marks = true}) {
  _follow();
  _pointing = false;
  if (marks) _withhold(false);
}

/// A press has moved what is marked within what keeps the focus, as from one row to another.
void focusPressed() => _withhold(_withheld || _pointing);

void _withhold(bool withheld) {
  if (_withheld == withheld) return;
  _withheld = withheld;
  _again();
}

void _follow() {
  final manager = FocusManager.instance;
  final now = manager.primaryFocus;
  // A window that is left has its focus at the root until it is come back to.
  if (identical(now, _at) || identical(now, manager.rootScope)) return;
  _at = now;
  _withheld =
      _pointing ||
      _hovering ||
      manager.highlightMode == FocusHighlightMode.touch;
}

void _pointer(PointerEvent event) {
  if (event is PointerHoverEvent) {
    _hovering = true;
    // The focus it asked for is applied by a microtask that is before this one.
    scheduleMicrotask(() => _hovering = false);
  } else if (event is PointerDownEvent) {
    // A focus that came before this is not the press's.
    _follow();
    _pointing = true;
    if (isTouch(event.kind)) _withhold(true);
  }
}

// Flutter tells of a new highlight mode where it is changed, in a build too, where nothing may be marked dirty.
void _turns(FocusHighlightMode _) {
  final scheduler = SchedulerBinding.instance;
  scheduler.schedulerPhase == SchedulerPhase.persistentCallbacks
      ? scheduler.addPostFrameCallback((_) => _again())
      : _again();
}

KeyEventResult _key(KeyEvent event) {
  final key = event.logicalKey;
  if (event is! KeyUpEvent && !modifierKeys.contains(key)) {
    focusKeyed(marks: isOk(key) || _finding.contains(key));
  }
  return KeyEventResult.ignored;
}

/// Builds again what is around the focus and draws a mark of it.
void _again() {
  focusMarkChanges.value++;
  final at = _watched?.primaryFocus?.context;
  if (at is! Element || !at.mounted) return;
  at.visitAncestorElements((element) {
    if (element.widget
        case ShowsFocusMark() ||
            ButtonStyleButton() ||
            SegmentedButton() ||
            Switch()) {
      element.markNeedsBuild();
    }
    return true;
  });
}
