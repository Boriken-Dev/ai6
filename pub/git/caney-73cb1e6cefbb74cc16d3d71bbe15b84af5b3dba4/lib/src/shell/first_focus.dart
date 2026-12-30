import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'arrow_keys.dart';
import 'arrow_scroll.dart' show reveal;
import 'edges.dart';
import 'enters_chosen.dart';
import 'kept_alive.dart';
import 'picture_frame.dart';
import 'reach.dart';

/// Where arrows steer ([Steering.arrows]), gives the focus to a control in [child]: as it appears, and as what had the
/// focus in it goes, to what takes its place. With a pointer or a keyboard it does nothing. `ShellDialog` and
/// `EmptyState` have it built in; `ARROWS.md` has every rule.
///
/// The control is the one with `autofocus`, else the row that is chosen, else the first that is read, of those in
/// view. A text field has it at rest, its `autofocus` too: no keyboard on the screen until OK. A field to be typed into
/// at once is given the focus by the app's own `requestFocus`, or stands outside.
///
/// Nothing is taken from anybody: not from what has the focus beside it, in another window, in a dialog over it or in
/// a `PictureList`.
class FirstFocus extends StatefulWidget {
  const FirstFocus({super.key, required this.child});

  /// Marks the control in [child] that the enclosing [FirstFocus] begins at,
  /// without Flutter's `autofocus`, so nothing is taken from another focus scope.
  const factory FirstFocus.here({Key? key, required Widget child}) =
      _FirstFocusHere;

  final Widget child;

  @override
  State<FirstFocus> createState() => _FirstFocusState();
}

final class _FirstFocusHere extends FirstFocus {
  const _FirstFocusHere({super.key, required super.child});

  @override
  State<FirstFocus> createState() => _FirstFocusHereState();
}

class _FirstFocusHereState extends State<FirstFocus> {
  @override
  Widget build(BuildContext context) => widget.child;
}

/// The node of a [FirstFocus], by which one knows another within it.
class _Node extends FocusNode {
  _Node()
    : super(
        debugLabel: 'FirstFocus',
        canRequestFocus: false,
        skipTraversal: true,
      );
}

class _FirstFocusState extends State<FirstFocus> {
  final _node = _Node();

  var _arrows = false, _shown = true;

  /// Something in it is to be given the focus, once there is something and nobody else has it.
  var _owed = false;

  var _afterFrame = false, _soon = false;

  /// What in it had the focus last, until somebody took it elsewhere, and the innermost `FirstFocus` it was in.
  FocusNode? _had, _within;

  /// Where Flutter put the focus as [_had] went, and the text of a field there: nobody's until anything happens there.
  FocusNode? _fellTo;
  String? _fellWith;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final arrows = byArrows(context);
    final shown = KeptAlive.shownOf(context);
    if (arrows && (!_arrows || shown && !_shown)) _owed = true;
    _shown = shown;
    if (arrows && !_arrows) {
      _arrows = true;
      FocusManager.instance.addListener(_checkSoon);
      HardwareKeyboard.instance.addHandler(_keyed);
      GestureBinding.instance.pointerRouter.addGlobalRoute(_pointed);
    } else if (!arrows) {
      _stop();
    }
    _checkAfterFrames();
  }

  @override
  void dispose() {
    _stop();
    _node.dispose();
    super.dispose();
  }

  void _stop() {
    if (!_arrows) return;
    FocusManager.instance.removeListener(_checkSoon);
    HardwareKeyboard.instance.removeHandler(_keyed);
    GestureBinding.instance.pointerRouter.removeGlobalRoute(_pointed);
    _arrows = _owed = false;
    _had = _within = _fellTo = null;
  }

  bool _keyed(KeyEvent event) {
    if (event is KeyDownEvent) _fellTo = null;
    return false;
  }

  void _pointed(PointerEvent event) {
    if (event is PointerDownEvent) _fellTo = null;
  }

  // Asked after each frame that is drawn while it has or is owed something, and draws none: what takes another's place is
  // there before Flutter gives it an `autofocus`, which would open the keyboard.
  void _checkAfterFrames() {
    if (_afterFrame || !_owed && _had == null) return;
    _afterFrame = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _afterFrame = false;
      if (!mounted || !_arrows) return;
      _check();
      _checkAfterFrames();
    });
  }

  // After the focus changes that are on their way.
  void _checkSoon() {
    if (_soon) return;
    _soon = true;
    scheduleMicrotask(() {
      _soon = false;
      if (!mounted || !_arrows) return;
      _check(settled: true);
      _checkAfterFrames();
    });
  }

  /// [settled]: what this frame asked for has the focus by now.
  void _check({bool settled = false}) {
    // Under a page or a dialog nothing is had or lost.
    if (!isInFront(context)) return;
    // Hidden, as a kept section behind another: what it had is forgotten, and back it takes only from nobody.
    if (_node.ancestors.any((node) => !node.descendantsAreFocusable)) {
      _owed |= _had != null;
      _had = _fellTo = null;
      return;
    }
    final now = ArrowKeysState.nextFocus();
    if (_isOurs(now)) return _has(now);
    final other = _other(now);
    if (other != _fellTo ||
        fieldOf(_fellTo)?.textEditingValue.text != _fellWith) {
      _fellTo = null;
    }
    if (_had case final had?) {
      if (!_holds(had)) {
        _had = null;
        // One within that has something to give the focus to gives it.
        _owed =
            _within == _node || _open(_within!).every((n) => n.skipTraversal);
        _fellTo = other;
        _fellWith = fieldOf(other)?.textEditingValue.text;
      } else if (other != null && _isSomebodys(other)) {
        _had = null;
      }
    }
    // With the focus at the root the person is in no window of ours.
    if (!_owed || now == FocusManager.instance.rootScope) return;
    if (other != null) {
      if (other != _fellTo) {
        // Else it is on a page under this one, which the focus is leaving for this.
        if (_isSomebodys(other)) _owed = false;
        return;
      }
      if (_viewOf(other) != _viewOf(_node)) return;
    }
    _give(settled);
  }

  void _give(bool settled) {
    final open = [..._open(_node)];
    final stops = [...open.where((node) => !node.skipTraversal)];
    final here = stops.where(_isHere).firstOrNull;
    if (here != null) {
      final marked = chosenBeside(here, stops);
      final rivals = [
        ...open.where((node) => node != marked && asksFocus(node)),
      ];
      // Against an `autofocus` it is taken at once, as a field that asks is; else after all this frame asks for.
      if (!settled) {
        if (rivals.isEmpty) return _checkSoon();
        for (final rival in rivals) {
          // Flutter drops an `autofocus` whose scope has a control by then. No keyboard comes with this.
          rival.requestFocus();
          rival.consumeKeyboardToken();
        }
      }
      _take(marked, asked: true);
      return;
    }
    final asked = open.where(asksFocus).firstOrNull;
    // A field that asks is taken at once, before Flutter would give it the focus with a keyboard.
    if (asked != null && (settled || fieldOf(asked) != null)) {
      _take(asked, asked: true);
      return;
    }
    // Anything else after all that this frame asks for, the app's own `requestFocus` among it.
    if (!settled) return _checkSoon();
    final seen = [...stops.where((node) => !seenPlace(node).isEmpty)];
    final whole = seen.where((node) => seenPlace(node) == placeOf(node));
    final first = entryOf(whole) ?? entryOf(seen) ?? entryOf(stops);
    if (first != null) _take(chosenBeside(first, stops));
  }

  /// Whether [node] stands inside a [FirstFocus.here] within this [FirstFocus].
  bool _isHere(FocusNode node) {
    final context = node.context;
    if (context == null) return false;
    var found = false;
    context.visitAncestorElements((element) {
      if (element.widget is _FirstFocusHere) {
        found = true;
        return false;
      }
      return !identical(element.widget, widget);
    });
    return found;
  }

  /// What in [within] can be given the focus.
  Iterable<FocusNode> _open(FocusNode within) => within.descendants.where(
    (node) =>
        node is! FocusScopeNode &&
        _holds(node) &&
        isInFront(node.context!) &&
        !_isPictures(node),
  );

  void _has(FocusNode node) {
    _had = node;
    _within = node.ancestors.whereType<_Node>().firstOrNull;
    _owed = false;
    _fellTo = null;
  }

  void _take(FocusNode node, {bool asked = false}) {
    _has(node);
    final keys = ArrowKeys.of(context);
    // What is no field and asks, as a terminal, has it as its own `autofocus` would.
    if (keys == null || asked && fieldOf(node) == null) {
      node.requestFocus();
      reveal(node);
    } else {
      keys.rest(node);
    }
  }

  /// Whether [node] can still have the focus, and is not put `Offstage`.
  static bool _holds(FocusNode node) {
    final context = node.context;
    if (context == null ||
        !context.mounted ||
        node.parent == null ||
        !node.canRequestFocus) {
      return false;
    }
    for (var at = context.findRenderObject(); at != null; at = at.parent) {
      if (at
          case RenderOffstage(offstage: true) ||
              RenderSliverOffstage(offstage: true)) {
        return false;
      }
    }
    return true;
  }

  /// Whether [node] is a scope or a control, and not one that is only there to hold what nobody has.
  static bool _counts(FocusNode node) =>
      node is FocusScopeNode ||
      !node.skipTraversal ||
      ArrowKeysState.hasOwnKeys(node);

  bool _isOurs(FocusNode node) =>
      node is! FocusScopeNode &&
      _holds(node) &&
      _counts(node) &&
      node.ancestors.contains(_node);

  /// [node], which has the focus, where it is somebody else's: not in this and not around it.
  FocusNode? _other(FocusNode node) =>
      _holds(node) &&
          _counts(node) &&
          !_node.ancestors.contains(node) &&
          !node.ancestors.contains(_node)
      ? node
      : null;

  /// Whether somebody is at [node]: it is on a page that is in front, and in another window it is more than a scope,
  /// which is all a window nobody chose anything in has.
  bool _isSomebodys(FocusNode node) =>
      isInFront(node.context!) &&
      (node is! FocusScopeNode || _viewOf(node) == _viewOf(_node));

  static Object? _viewOf(FocusNode node) =>
      node.context?.findAncestorWidgetOfExactType<View>()?.view;

  /// Whether [node] is in a `PictureFrame` within this that has a picture: the frame says where its own focus begins.
  bool _isPictures(FocusNode node) {
    final frame = node.context!.findAncestorWidgetOfExactType<PictureFrame>();
    return frame?.picture != null &&
        frame != context.findAncestorWidgetOfExactType<PictureFrame>();
  }

  @override
  Widget build(BuildContext context) => Focus(
    focusNode: _node,
    canRequestFocus: false,
    skipTraversal: true,
    includeSemantics: false,
    child: widget.child,
  );
}
