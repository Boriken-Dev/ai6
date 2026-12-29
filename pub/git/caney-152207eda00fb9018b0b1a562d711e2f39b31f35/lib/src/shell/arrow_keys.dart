import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'arrow_scroll.dart';
import 'edges.dart';
import 'focus_mark.dart';
import 'key_claims.dart';
import 'reach.dart';

/// What a remote's arrows do below it, an app's own widgets among them: they go from one thing to the next that lies that way,
/// and at the edge of a part where its [ArrowEdge] says. A held arrow stays within the part.
///
/// A text field that an arrow comes to is as a button is: no keyboard comes onto the screen, and every arrow goes on. OK, or a letter of
/// a keyboard, begins to type. From then on left and right are the caret's, and so are up and down in a text of several lines
/// until its start or its end. Once the keyboard on the screen is closed the field is as it was before.
///
/// What arrows move something within (a plot, a terminal) rests the same way until OK, and OK lets go of it: [keyAt].
class ArrowKeys extends StatefulWidget {
  const ArrowKeys({
    super.key,
    required this.arrows,
    this.opensField = true,
    required this.child,
  });

  /// Whether arrows are all there is. Otherwise nothing here is different.
  final bool arrows;

  /// Whether a field that has the focus is typed into as [arrows] ends. Not after a touch, which would raise the
  /// keyboard on the screen over what was touched.
  final bool opensField;
  final Widget child;

  static ArrowKeysState? of(BuildContext context) =>
      context.getInheritedWidgetOfExactType<_ArrowKeysHere>()?.state;

  @override
  State<ArrowKeys> createState() => ArrowKeysState();
}

class ArrowKeysState extends State<ArrowKeys> with WidgetsBindingObserver {
  /// What has the focus and leaves the arrows alone: a field that is not typed into, a plot nobody took hold of.
  FocusNode? _resting;
  double _keyboard = 0;

  /// The last key was one that is held.
  bool _held = false;

  /// A key that did all it is to do, until it comes up.
  PhysicalKeyboardKey? _spent;

  /// The frames below, which know where the keys begin in them.
  final frames = <ArrowFrame>{};

  /// What a person saw the focus at last.
  WeakReference<FocusNode>? _last;

  bool get arrows => widget.arrows;

  /// The states with arrows alone, and how the focus was shown before a key of theirs: null while none lit it.
  static final _shown = <ArrowKeysState>{};
  static FocusHighlightStrategy? _before;

  /// Flutter's own widgets show the focus only after a key it takes for a keyboard's. On Android one that comes from no device (a
  /// television's remote over HDMI) is not, so where arrows are all there is its keys light the focus here, until a touch.
  void _showFocus(bool arrows) {
    final had = _shown.isNotEmpty;
    arrows ? _shown.add(this) : _shown.remove(this);
    if (had == _shown.isNotEmpty) return;
    final keys = HardwareKeyboard.instance;
    final pointers = GestureBinding.instance.pointerRouter;
    if (!had) {
      watchFocus();
      forgetAsAppReturns(_forgetMark);
      _onTouch = null;
      keys.addHandler(_lights);
      pointers.addGlobalRoute(_touched);
      FocusManager.instance.addEarlyKeyEventHandler(_marksOnly);
      return;
    }
    keys.removeHandler(_lights);
    FocusManager.instance.removeEarlyKeyEventHandler(_marksOnly);
    pointers.removeGlobalRoute(_touched);
    // Each button on the screen hears it and calls setState, which it may not while this one is being built or taken away.
    WidgetsBinding.instance
      ..addPostFrameCallback((_) {
        if (_shown.isEmpty) _putOut();
      })
      ..ensureVisualUpdate();
  }

  /// The key whose press only marked the focus: it does nothing else, however long it is held.
  static PhysicalKeyboardKey? _onlyMarks;

  /// Whether the next key is one on a touched screen: true from a touch to that key, null before the first of either.
  static bool? _onTouch;

  static bool _lights(KeyEvent event) {
    if (event is! KeyDownEvent) return false;
    if (event.physicalKey == _onlyMarks) _onlyMarks = null;
    final manager = FocusManager.instance;
    // Asked before Flutter counts this key. A modifier leaves the answer for the key after it.
    final touch = _onTouch ??=
        manager.highlightMode == FocusHighlightMode.touch;
    final key = event.logicalKey;
    if (modifierKeys.contains(key)) return false;
    _onTouch = false;
    final steers = _directionOf(key) != null || isOk(key);
    if (!steers && key != LogicalKeyboardKey.tab) return false;
    if (steers && touch && _shows(manager.primaryFocus)) {
      _onlyMarks = event.physicalKey;
    }
    if (_before == null) {
      _before = manager.highlightStrategy;
      manager.highlightStrategy = FocusHighlightStrategy.alwaysTraditional;
    }
    return false;
  }

  /// Whether a first key at [node] may only mark it, where arrows are all there is. Not at a field, which shows the
  /// focus by its border and its caret, nor at keys that are not caney's: a terminal's, those of an app's own `Focus`.
  static bool _shows(FocusNode? node) =>
      isSeen(node) &&
      !hasOwnKeys(node) &&
      fieldOf(node) == null &&
      (ArrowKeys.of(node!.context!)?.arrows ?? false);

  /// Whether [node], which has the focus, is something a person sees it at.
  static bool isSeen(FocusNode? node) =>
      node != null &&
      node is! FocusScopeNode &&
      !node.skipTraversal &&
      !_isGone(node);

  /// Whether keys at [node] have a use of their own there: a terminal's, those of an app's own `Focus`. Not those of
  /// caney's controls.
  static bool hasOwnKeys(FocusNode? node) =>
      node != null &&
      node is! FocusScopeNode &&
      node.onKeyEvent != null &&
      (node.context?.mounted ?? false) &&
      node.context!.widget is! ControlFocus;

  /// Marks the focus from this key on, as the keys of arrows alone do, before there is a state of arrows to.
  static void light() {
    _onTouch = false;
    if (_before != null) return;
    final manager = FocusManager.instance;
    _before = manager.highlightStrategy;
    manager.highlightStrategy = FocusHighlightStrategy.alwaysTraditional;
  }

  /// Undoes [light], unless a state of arrows is there.
  static void unlight() {
    if (_shown.isEmpty) _putOut();
  }

  /// The press of [key] has marked the focus, and it does nothing else.
  static void takeFirst(PhysicalKeyboardKey key) => _onlyMarks = key;

  static void _forgetMark() => _onlyMarks = null;

  // Also keeps what an OK opened from hearing the rest of it, where the app or a terminal had the press.
  static KeyEventResult _marksOnly(KeyEvent event) {
    final rest = isRestOfLeftOk(event);
    if (event is KeyDownEvent) {
      final node = FocusManager.instance.primaryFocus;
      if ((fieldOf(node) != null || hasOwnKeys(node)) &&
          (ArrowKeys.of(node!.context!)?.arrows ?? false)) {
        leaveOk(event);
      }
    }
    return rest || event.physicalKey == _onlyMarks
        ? KeyEventResult.handled
        : KeyEventResult.ignored;
  }

  static void _touched(PointerEvent event) {
    if (event is PointerDownEvent && isTouch(event.kind)) {
      _onTouch = true;
      _putOut();
    }
  }

  static void _putOut() {
    if (_before case final before?) {
      _before = null;
      FocusManager.instance.highlightStrategy = before;
    }
  }

  @override
  void initState() {
    super.initState();
    if (widget.arrows) _showFocus(true);
    WidgetsBinding.instance.addObserver(this);
    FocusManager.instance
      ..addListener(_moved)
      ..addEarlyKeyEventHandler(_past);
  }

  @override
  void didUpdateWidget(ArrowKeys oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.arrows != widget.arrows) _showFocus(widget.arrows);
    if (!oldWidget.arrows || widget.arrows || !widget.opensField) return;
    if (_resting == null) return;
    // Nothing else would open it: a field that has the focus is typed into where there is more than arrows.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final field = fieldOf(_resting);
      if (mounted && !widget.arrows && field != null) _type(field);
    });
  }

  @override
  void dispose() {
    _showFocus(false);
    WidgetsBinding.instance.removeObserver(this);
    FocusManager.instance
      ..removeListener(_moved)
      ..removeEarlyKeyEventHandler(_past);
    super.dispose();
  }

  void _moved() {
    final now = FocusManager.instance.primaryFocus;
    if (now != _resting) _resting = null;
    if (widget.arrows && now != null && !now.skipTraversal) {
      if (now is! FocusScopeNode) _last = WeakReference(now);
    }
  }

  @override
  void didChangeMetrics() {
    final before = _keyboard;
    _keyboard = View.of(context).viewInsets.bottom;
    final focused = FocusManager.instance.primaryFocus;
    if (!widget.arrows || before == 0 || _keyboard > 0) return;
    if (fieldOf(focused) != null) {
      _resting = focused;
    }
  }

  static TraversalDirection? _directionOf(LogicalKeyboardKey key) =>
      switch (key) {
        LogicalKeyboardKey.arrowUp => TraversalDirection.up,
        LogicalKeyboardKey.arrowDown => TraversalDirection.down,
        LogicalKeyboardKey.arrowLeft => TraversalDirection.left,
        LogicalKeyboardKey.arrowRight => TraversalDirection.right,
        _ => null,
      };

  /// Whether the field that has the focus has a use of its own for [event]. False where no field has it.
  bool keeps(KeyEvent event) {
    final focused = FocusManager.instance.primaryFocus;
    final field = fieldOf(focused);
    if (field == null || focused == _resting) return false;
    final caret = field.textEditingValue.selection;
    return switch (_directionOf(event.logicalKey)) {
      TraversalDirection.up => field.widget.maxLines != 1 && caret.start > 0,
      TraversalDirection.down =>
        field.widget.maxLines != 1 &&
            caret.end < field.textEditingValue.text.length,
      _ => true,
    };
  }

  /// The rest of a held key does nothing to what has the focus now.
  void spend(KeyEvent held) => _spent = held.physicalKey;

  /// Whether the arrows go on past [node], which has the focus.
  bool restsAt(FocusNode node) => widget.arrows && node == _resting;

  /// Lets the arrows go on past [node], which has the focus, until OK.
  void letGo(FocusNode node) {
    if (widget.arrows) _resting = node;
  }

  /// A key for [node], within which arrows move something. OK takes hold of it, and lets go. Null for a key that is the thing's own;
  /// [KeyEventResult.ignored] for an arrow that goes on past it. With [enterIsIts], Enter does not let go.
  KeyEventResult? keyAt(
    FocusNode node,
    KeyEvent event, {
    bool enterIsIts = false,
  }) {
    if (!widget.arrows || event is KeyUpEvent) return null;
    final key = event.logicalKey;
    final rests = restsAt(node);
    if (isOk(key) && (rests || !enterIsIts || !_isEnter(key))) {
      if (event is KeyDownEvent) _resting = rests ? null : node;
      return KeyEventResult.handled;
    }
    return rests && _directionOf(key) != null ? KeyEventResult.ignored : null;
  }

  static bool _isEnter(LogicalKeyboardKey key) =>
      key == LogicalKeyboardKey.enter || key == LogicalKeyboardKey.numpadEnter;

  /// Gives [node] the focus as an arrow does.
  void rest(FocusNode node) {
    if (node == FocusManager.instance.primaryFocus) return;
    node.requestFocus();
    _arrived();
  }

  /// Moves the focus as an arrow does. False where nothing lies that way.
  bool go(TraversalDirection direction) {
    final from = FocusManager.instance.primaryFocus;
    if (from?.context == null) return false;
    final went = _isGone(from!)
        ? _beginIn(from, direction) || _beginAbove(from, direction)
        : switch (from) {
            final FocusScopeNode scope => _begin(scope, direction),
            _ => _beginIn(from, direction) || _leave(from, direction),
          };
    if (went && _next() != from) _arrived();
    return went;
  }

  /// Whether [node], which has the focus, is nowhere a person is: removed, or in what is hidden, as a kept panel behind another
  /// section is. An arrow takes it for nothing.
  static bool _isGone(FocusNode node) =>
      !(node.context?.mounted ?? false) || !node.canRequestFocus;

  /// From what is around [node], which is gone, where no frame says where the keys begin.
  bool _beginAbove(FocusNode node, TraversalDirection direction) {
    for (final scope in node.ancestors.whereType<FocusScopeNode>()) {
      if (scope.context != null && !_isGone(scope)) {
        return _begin(scope, direction);
      }
    }
    return false;
  }

  bool _beginIn(FocusNode from, TraversalDirection direction) {
    if (!frames.any((frame) => frame.begins(from))) return false;
    // Text alone shows no focus, so the first arrow scrolls it already.
    if (_next() case final FocusScopeNode scope when scope.context != null) {
      scrollIn(scope.context!, direction);
    }
    return true;
  }

  /// From [scope], in which nothing a person sees has the focus.
  bool _begin(FocusScopeNode scope, TraversalDirection direction) {
    final last = _last?.target;
    if (last != null && _isOpen(last) && last.ancestors.contains(scope)) {
      last.requestFocus();
      return true;
    }
    if (_beginIn(scope, direction)) return true;
    final nodes = scope.traversalDescendants.toList();
    final seen = entryOf(nodes.where((node) => !seenPlace(node).isEmpty));
    if (seen != null) {
      seen.requestFocus();
      return true;
    }
    if (scrollIn(scope.context!, direction)) return true;
    if (!_held && _atEdge(scope, direction, (edge) => edge.after)) return true;
    if (entryOf(nodes) case final entry?) {
      entry.requestFocus();
      return true;
    }
    return !scrolls(scope.context!) &&
        !_isPopup(scope) &&
        frames.any((frame) => frame.lost());
  }

  bool _leave(FocusNode from, TraversalDirection direction) =>
      _atEdge(from, direction, (edge) => edge.before) ||
      isFarAway(from, direction) && scrollAround(from, direction) ||
      (_byRow(from, direction) ?? _byPlace(from, direction)) &&
          _landed(from, direction) ||
      scrollAround(from, direction) ||
      scrollBeside(from, direction) ||
      _toScrolledAway(from, direction) ||
      _atEdge(from, direction, (edge) => edge.after);

  /// What else than [from] takes the focus in its scope.
  static Iterable<FocusNode> _others(FocusNode from) =>
      from.nearestScope!.traversalDescendants.where((node) => node != from);

  /// Else a later arrow the other way goes back to where Flutter's own last move began.
  static void _forget(FocusNode from) =>
      FocusTraversalGroup.maybeOf(from.context!)
          ?.invalidateScopeData(from.nearestScope!);

  /// Flutter's move, which goes by where a thing lies, seen or not: where it came to what a scroll view cut off, what
  /// is seen that way is taken instead, and the view is put back.
  bool _byPlace(FocusNode from, TraversalDirection direction) {
    // All asked before the move, which scrolls to what it comes to. True for what none of was seen.
    final cut = {
      for (final node in _others(from))
        if (isCutOff(node, from)) node: seenPlace(node, from: from).isEmpty,
    };
    final seen = cut.isEmpty
        ? null
        : nearestSeen(from, _others(from), direction);
    final putBack = holdScrolls(cut.keys);
    if (!from.focusInDirection(direction)) return false;
    final to = _next();
    final hidden = cut[to];
    // What is partly seen is taken where nothing else is.
    if (hidden == null || to == seen || seen == null && !hidden) return true;
    putBack();
    if (seen == null) {
      _forget(from);
      from.requestFocus();
      return false;
    }
    seen.requestFocus();
    return true;
  }

  /// Where nothing that is seen lies that way, to what a scroll view there has out of sight.
  bool _toScrolledAway(FocusNode from, TraversalDirection direction) {
    final to = nearestScrolledAway(from, _others(from), direction);
    if (to == null || _held && _partOf(from) != _partOf(to)) return false;
    _forget(from);
    to.requestFocus();
    return true;
  }

  /// Flutter's move, but to and from an end of a range, which to Flutter is a point at its start: up and down come to a range
  /// where all of it lies, and leave it from there. And to and from an [ArrowRow], in which they come to what is nearest to being
  /// level with [from]. Null where neither is concerned.
  bool? _byRow(FocusNode from, TraversalDirection direction) {
    if (direction == TraversalDirection.left ||
        direction == TraversalDirection.right) {
      return null;
    }
    final own = rangeOf(from);
    final others = _others(from)
        .where((node) => own == null || rangeOf(node) != own);
    FocusNode? nearest(Iterable<FocusNode> nodes) => nearestTo(
      placeInRow(from),
      nodes,
      direction,
      place: (node) => seenPlace(node, from: from, place: placeInRow),
    );
    // As Flutter does: on through the view the focus is in, before what lies beside it.
    ScrollableState? viewOf(FocusNode node) => node.context?.mounted ?? false
        ? Scrollable.maybeOf(node.context!, axis: Axis.vertical)
        : null;
    final view = viewOf(from);
    var to =
        (view == null
            ? null
            : nearest(others.where((node) => viewOf(node) == view))) ??
        nearest(others);
    final row = to == null ? null : ArrowRow.of(to);
    // Within a row the nearest stop is the one: what is level with it there may be where the arrow came from.
    if (row != null && row != ArrowRow.of(from)) {
      to = _levelIn(row, to!, from);
    }
    final range = to == null ? null : rangeOf(to);
    if (own == null &&
        range == null &&
        row == null &&
        ArrowRow.of(from) == null) {
      return null;
    }
    if (to == null) return false;
    _forget(from);
    final up = direction == TraversalDirection.up;
    // From below the far end is come to, so that Up passes both too.
    (up && range != null ? _endsOf(to, range).last : to).requestFocus();
    return true;
  }

  /// What is most level with [from] of all in [row] that is beside [first].
  static FocusNode _levelIn(Element row, FocusNode first, FocusNode from) {
    final at = placeOf(first), middle = placeOf(from).center.dx;
    double away(FocusNode node) => (placeOf(node).center.dx - middle).abs();
    return first.nearestScope!.traversalDescendants
        .where(
          (node) =>
              ArrowRow.of(node) == row &&
              entryOf([node]) != null &&
              !seenPlace(node, from: from).isEmpty &&
              placeOf(node).top < at.bottom &&
              placeOf(node).bottom > at.top,
        )
        .fold(first, (best, node) => away(node) < away(best) ? node : best);
  }

  /// The focus of each end of [range], the one [end] is among, in order.
  static List<FocusNode> _endsOf(FocusNode end, Element range) => [
    for (final node in end.nearestScope!.traversalDescendants)
      if (rangeOf(node) == range) node,
  ];

  /// After a move within the scope of [from]: on into a scope it came to, past one with nothing in it, and back where a held arrow left the
  /// part.
  bool _landed(FocusNode from, TraversalDirection direction) {
    var to = _next();
    if (to is FocusScopeNode) {
      final empty = to;
      final next =
          entryOf(empty.traversalDescendants) ??
          (scrolls(empty.context!) ? empty : null) ??
          _nearest(
            from,
            _others(
              from,
            ).where((node) => node != empty && !node.ancestors.contains(empty)),
            direction,
          );
      if (next == null) {
        from.requestFocus();
        return false;
      }
      next.requestFocus();
      to = next;
    } else if (ModalRoute.of(to.context!)?.isCurrent == false) {
      // A page beneath the one that is seen is still there to be found.
      final next = _nearest(from, _others(from), direction);
      (next ?? from).requestFocus();
      if (next == null) return false;
      to = next;
    }
    if (_held && _partOf(from) != _partOf(to)) {
      from.requestFocus();
      return false;
    }
    return true;
  }

  /// What lies that way, what is seen before what is scrolled away.
  static FocusNode? _nearest(
    FocusNode from,
    Iterable<FocusNode> nodes,
    TraversalDirection direction,
  ) =>
      nearestSeen(from, nodes, direction) ??
      nearestScrolledAway(from, nodes, direction);

  Element? _partOf(FocusNode node) {
    Element? part;
    node.context?.visitAncestorElements((element) {
      if (element.widget is ArrowEdge) part = element;
      return part == null && element != context;
    });
    return part;
  }

  /// Asks each part that [from] is in, from the nearest out, where [direction] goes.
  bool _atEdge(
    FocusNode from,
    TraversalDirection direction,
    bool Function(TraversalDirection)? Function(ArrowEdge) which,
  ) {
    if (_held) return false;
    var went = false;
    from.context?.visitAncestorElements((element) {
      if (element.widget case final ArrowEdge edge) {
        went = which(edge)?.call(direction) ?? false;
      }
      return !went && element != context;
    });
    return went;
  }

  static bool _isPopup(FocusNode node) =>
      ModalRoute.of(node.context!) is PopupRoute;

  /// Goes to what lies that way beyond the scope that has the focus, in what is around it up to [within].
  bool goOut(TraversalDirection direction, {required FocusNode within}) {
    final from = FocusManager.instance.primaryFocus;
    if (from?.context == null || _isPopup(from!)) return false;
    final scopes = [
      if (from is FocusScopeNode) from,
      ...from.ancestors
          .takeWhile((node) => node != within)
          .whereType<FocusScopeNode>(),
    ];
    // Beyond the whole of a scope first: what lies over it, as a notice does, only where nothing else is that way.
    for (final whole in const [true, false]) {
      for (final (i, scope) in scopes.indexed) {
        final around = i + 1 < scopes.length ? scopes[i + 1] : within;
        final to = nearestSeen(
          from,
          around.traversalDescendants.where(
            (node) => !node.ancestors.contains(scope),
          ),
          direction,
          beyond: whole ? scope.rect : null,
        );
        if (to == null) continue;
        _enterAt(to, around);
        return true;
      }
    }
    if (scopes.isEmpty) return false;
    final away = nearestScrolledAway(
      from,
      within.traversalDescendants.where(
        (node) => !node.ancestors.contains(scopes.first),
      ),
      direction,
    );
    if (away != null) _enterAt(away, within);
    return away != null;
  }

  /// Gives [to] the focus, or what had it last in the scope below [around] that [to] is in: a scope is entered where it
  /// was left.
  static void _enterAt(FocusNode to, FocusNode around) {
    final into = to.ancestors
        .takeWhile((node) => node != around)
        .whereType<FocusScopeNode>()
        .lastOrNull;
    final last = into == null ? null : lastIn(into);
    (last != null && _isOpen(last) ? last : to).requestFocus();
  }

  static bool _isOpen(FocusNode node) => entryOf([node]) != null;

  /// What is to have the focus, which the manager gives it a moment later.
  static FocusNode _next() {
    FocusNode node = FocusManager.instance.rootScope;
    while (node is FocusScopeNode && node.focusedChild != null) {
      node = node.focusedChild!;
    }
    return node;
  }

  void _arrived() {
    if (!widget.arrows) return;
    final node = _next();
    // Without its token, and with a caret already, what is typed into asks for no keyboard as it gets the focus.
    node.consumeKeyboardToken();
    _resting = node;
    if (node is! FocusScopeNode) reveal(node);
    final field = fieldOf(node);
    if (field == null) return;
    final value = field.textEditingValue;
    if (!value.selection.isValid) {
      field.widget.controller.selection = TextSelection.collapsed(
        offset: value.text.length,
      );
    }
  }

  /// Arrows go on past what has its own for them and would keep them, or choose on the way: a radio of a group takes all four,
  /// and a slider up and down too, where left and right are enough for it. `NavigationMode.directional` would say so for the
  /// sliders, and make all that is disabled or has `canRequestFocus: false` take the focus.
  KeyEventResult _past(KeyEvent event) {
    final direction = _directionOf(event.logicalKey);
    final focused = FocusManager.instance.primaryFocus;
    final at = focused?.context;
    if (event is KeyUpEvent ||
        isSpentRepeat(event) ||
        event.physicalKey == _onlyMarks ||
        at == null ||
        !at.mounted ||
        ArrowKeys.of(at) != this) {
      return KeyEventResult.ignored;
    }
    if (direction == null) return _unseen(focused!, event);
    if (!widget.arrows) return KeyEventResult.ignored;
    final upright =
        direction == TraversalDirection.up ||
        direction == TraversalDirection.down;
    final slider =
        upright && at.findAncestorWidgetOfExactType<Slider>() != null;
    final range = upright ? rangeOf(focused!) : null;
    // What is hidden has no use for an arrow, though its own keys would still hear one.
    final gone = _isGone(focused!);
    if (!gone && !slider && range == null && !_isRadio(focused)) {
      return KeyEventResult.ignored;
    }
    _held = event is KeyRepeatEvent;
    final end = gone || range == null
        ? null
        : _otherEnd(range, focused, direction);
    if (end != null) {
      rest(end);
    } else {
      go(direction);
    }
    return KeyEventResult.handled;
  }

  /// OK presses nothing that is hidden, with a pointer too: the keys begin in what is seen, as at an arrow.
  KeyEventResult _unseen(FocusNode focused, KeyEvent event) {
    final key = event.logicalKey;
    if (!isOk(key) && key != LogicalKeyboardKey.space || !_isGone(focused)) {
      return KeyEventResult.ignored;
    }
    // Held on, it does not press what the keys came to either.
    spend(event);
    if (frames.any((frame) => frame.begins(focused))) {
      _arrived();
    } else {
      // The next one is for what is around it, a shortcut of the app's.
      focused.unfocus();
    }
    return KeyEventResult.handled;
  }

  static bool _isRadio(FocusNode node) {
    var radio = false;
    node.context!.visitAncestorElements((element) {
      if (element case StatefulElement(
        state: final RadioClient<Object?> client,
      )) {
        radio = client.focusNode == node;
      }
      return !radio;
    });
    return radio;
  }

  /// The ends of a range lie on one another to the focus, so up and down go from one to the other as between two rows. Null
  /// where [direction] leaves them.
  static FocusNode? _otherEnd(
    Element range,
    FocusNode from,
    TraversalDirection direction,
  ) {
    final ends = _endsOf(from, range);
    final to =
        ends.indexOf(from) + (direction == TraversalDirection.down ? 1 : -1);
    return to < 0 || to >= ends.length ? null : ends[to];
  }

  KeyEventResult _key(FocusNode _, KeyEvent event) {
    _held = event is KeyRepeatEvent;
    if (event.physicalKey == _spent) {
      if (_held) return KeyEventResult.handled;
      _spent = null;
    }
    if (!widget.arrows || event is KeyUpEvent) return KeyEventResult.ignored;
    final focused = FocusManager.instance.primaryFocus;
    final field = fieldOf(focused);
    if (field == null) return KeyEventResult.ignored;
    final keys = HardwareKeyboard.instance;
    if (keys.isControlPressed || keys.isMetaPressed || keys.isAltPressed) {
      return KeyEventResult.ignored;
    }
    final resting = focused == _resting;
    final key = event.logicalKey;
    if (_directionOf(key) case final direction?) {
      if (keeps(event)) return KeyEventResult.ignored;
      // While typing, a held key stops at the end of the text.
      if (resting || event is KeyDownEvent) go(direction);
      return KeyEventResult.handled;
    }
    if (field.widget.readOnly) {
      final pressed = field.context
          .findAncestorWidgetOfExactType<TextField>()
          ?.onTap;
      if (!isOk(key) || pressed == null) return KeyEventResult.ignored;
      if (event is KeyDownEvent) pressed();
      return KeyEventResult.handled;
    }
    if (isOk(key) && (resting || !_isEnter(key))) {
      if (event is KeyDownEvent) _type(field);
      return KeyEventResult.handled;
    }
    final letter = event.character;
    if (!resting || letter == null || letter.isEmpty) {
      return KeyEventResult.ignored;
    }
    // Backspace and Delete are a character of their own on some systems.
    if (letter.codeUnitAt(0) case < 0x20 || 0x7f) return KeyEventResult.ignored;
    _type(field);
    final value = field.textEditingValue;
    final place = value.selection.isValid
        ? value.selection
        : TextSelection.collapsed(offset: value.text.length);
    field.userUpdateTextEditingValue(
      value.replaced(place, letter),
      SelectionChangedCause.keyboard,
    );
    return KeyEventResult.handled;
  }

  void _type(EditableTextState field) {
    _resting = null;
    field.requestKeyboard();
  }

  @override
  Widget build(BuildContext context) => _ArrowKeysHere(
    state: this,
    child: Actions(
      // Without arrows alone the intent is the app's, and Flutter's, as anywhere.
      actions: widget.arrows
          ? {DirectionalFocusIntent: _Going(this)}
          : const <Type, Action<Intent>>{},
      child: Focus(
        canRequestFocus: false,
        skipTraversal: true,
        includeSemantics: false,
        onKeyEvent: _key,
        child: widget.child,
      ),
    ),
  );
}

/// A [Focus] of caney's whose keys are a control's: a remote's first key only marks it, as it does a button.
class ControlFocus extends Focus {
  const ControlFocus({
    super.key,
    super.focusNode,
    super.canRequestFocus,
    super.skipTraversal,
    super.includeSemantics,
    super.onKeyEvent,
    required super.child,
  });
}

/// What knows where the keys begin, once nothing a person sees has the focus.
abstract interface class ArrowFrame {
  /// Gives the focus to something, where [from], which has it, is around the whole frame. False elsewhere.
  bool begins(FocusNode from);

  /// Gives it to anything there is: nothing in the part that has it can be come to or scrolled.
  bool lost();
}

/// A part of a screen, which a held arrow does not leave. It may say where an arrow goes that does.
class ArrowEdge extends StatelessWidget {
  const ArrowEdge({super.key, this.before, this.after, required this.child});

  /// Asked before anything else is looked for that way, and once nothing in the same scope lies there. True for one that gave
  /// the focus to something.
  final bool Function(TraversalDirection direction)? before, after;
  final Widget child;

  @override
  Widget build(BuildContext context) => child;
}

/// 1 where [direction] is toward the end of a line, -1 toward its start, 0 for up and down.
int alongOf(BuildContext context, TraversalDirection direction) {
  final ltr = Directionality.of(context) == TextDirection.ltr;
  return switch (direction) {
    TraversalDirection.right => ltr ? 1 : -1,
    TraversalDirection.left => ltr ? -1 : 1,
    _ => 0,
  };
}

class _Going extends DirectionalFocusAction {
  _Going(this.keys);

  final ArrowKeysState keys;

  @override
  void invoke(DirectionalFocusIntent intent) => keys.go(intent.direction);
}

class _ArrowKeysHere extends InheritedWidget {
  const _ArrowKeysHere({required this.state, required super.child});

  final ArrowKeysState state;

  @override
  bool updateShouldNotify(_ArrowKeysHere old) => false;
}
