import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../look.dart';
import '../../windows.dart' show WindowFullscreen;
import '../appearance/in_force.dart' show LookInForce, LookSideOf;
import '../web/picture_catch.dart';
import 'arrow_scroll.dart' show reveal;
import 'back_handler.dart';
import 'breakpoints.dart';
import 'edges.dart' show asksFocus, fieldOf;
import 'escape_leaves.dart';
import 'kept_alive.dart';
import 'key_claims.dart';
import 'open_menus.dart';
import 'reach.dart';
import 'shell_words.dart';

/// Where a [PictureList] lies. In a window of a phone's width every one but [all] comes from the bottom.
enum PictureEdge {
  /// The side lines begin at: the left, and the right where text runs right to left.
  start,

  /// The other side.
  end,
  top,
  bottom,

  /// The whole window, as a guide.
  all,
}

/// Where the focus begins when a picture appears.
enum PictureStart {
  /// On the picture, whose arrows are then the app's: a reader that turns pages.
  picture,

  /// In the controls: a film with a remote.
  controls,
}

/// Which side of the look a list is drawn in.
enum PictureSide {
  /// Dark over a picture, the viewer's own over the ground, as the controls are.
  overPicture,

  /// The viewer's own always.
  viewer,
}

/// Who has the pointer over the picture in a browser, where a platform view may keep it from Flutter. Elsewhere it
/// changes nothing.
enum WebPointer {
  /// The picture hands taps and moves to Flutter, as widgets do and a `PictureSurface` does unless told otherwise.
  flutter,

  /// A platform view that would keep them and has no use for them: the frame takes them, by an element of its own
  /// over the picture.
  frame,

  /// A platform view with a use of its own for them, as a document viewer: no tap or move over it reaches Flutter, so
  /// the controls do not go by themselves.
  picture,
}

/// A list or a panel of the app's that a [PictureFrame] lays over the picture, opened by [PictureLayers.open].
@immutable
class PictureList {
  const PictureList({
    required this.edge,
    required this.builder,
    this.onBack,
    this.walk = true,
    this.takesKeys = true,
    this.side = PictureSide.overPicture,
    this.fillsNarrow = false,
    this.scrolls = true,
  });

  final PictureEdge edge;

  /// Asked again whenever the frame is built, so an app that builds its frame anew has the list drawn anew.
  final WidgetBuilder builder;

  /// Back's first ask while the list is open: true where the list took a step of its own, and it stays.
  final bool Function()? onBack;

  /// With false the list is one thing to the focus: no arrow moves it, and what the list leaves goes to the app.
  final bool walk;

  /// With false it stands while the keys go on to the app: it has no focus, a tap outside does nothing, and it goes by
  /// Back or [PictureLayers.close].
  final bool takesKeys;

  final PictureSide side;

  /// Whether a list at the start or the end has the whole width of a narrow window ([ShellBreakpoints.compact]).
  final bool fillsNarrow;

  /// Whether the frame scrolls what [builder] gives. False for a body that scrolls itself, as a `ListView`, which has
  /// the height that there is.
  final bool scrolls;
}

/// What is over the picture of a [PictureFrame]: the app keeps one, asks it to show and hide, and listens to it.
class PictureLayers extends ChangeNotifier {
  final _covered = ValueNotifier(EdgeInsets.zero);
  _PictureFrameState? _frame;
  var _shown = true, _held = false;
  String? _open;

  /// Whether the controls are shown.
  bool get controlsShown => _shown;

  /// The key of the list that is open, or that is to open as soon as the frame has it.
  String? get openList => _open;

  /// How far the controls and the open list reach into the frame from each edge, the safe area and the fade beyond a
  /// bar with them; a list over the whole window is not counted. For what the app draws on the picture, as captions.
  ValueListenable<EdgeInsets> get covered => _covered;

  /// Shows the controls, which then go by themselves as they may; shown, their time is counted anew.
  void showControls() {
    if (_shown) return _frame?._count();
    _shown = true;
    notifyListeners();
  }

  /// Takes the controls away, unless they are held.
  void hideControls() {
    if (_held || !_shown) return;
    _shown = false;
    notifyListeners();
  }

  /// Shows the controls and keeps them, whatever is tapped and however long, until `holdControls(false)`: for words
  /// with a button.
  void holdControls([bool hold = true]) {
    if (_held == hold && (!hold || _shown)) return;
    _held = hold;
    if (hold) _shown = true;
    notifyListeners();
  }

  /// Opens the list [id] of [PictureFrame.lists], in place of one that is open.
  void open(String id) {
    if (_open == id) return;
    _open = id;
    notifyListeners();
  }

  /// Closes the list that is open.
  void close() {
    if (_open == null) return;
    _open = null;
    notifyListeners();
  }

  /// What Back does here: the open list, else with a remote the controls. False where there was nothing to do, and Back
  /// is the app's or the route's.
  bool back() {
    final frame = _frame;
    if (frame != null) return frame._back();
    if (_open == null) return false;
    close();
    return true;
  }

  @override
  void dispose() {
    _covered.dispose();
    super.dispose();
  }
}

/// A picture that fills its room, edge to edge, with the app's controls and lists over it: a film, a live channel, a
/// book, a photo. The controls go by themselves, a tap or a mouse brings them back, and Back closes what is over the
/// picture before it leaves. `PICTURE.md` has every rule.
class PictureFrame extends StatefulWidget {
  const PictureFrame({
    super.key,
    required this.layers,
    required this.picture,
    this.ground,
    this.mayHide,
    this.hideAfter = const Duration(seconds: 4),
    this.hideWhileFocused = false,
    this.top,
    this.bottom,
    this.lists = const {},
    this.onKey,
    this.opens,
    this.child,
    this.tapArea,
    this.start,
    this.webPointer = WebPointer.flutter,
  });

  final PictureLayers layers;

  /// Fills the frame. No layer builds, moves or resizes it. Null: there is none, and [ground] is seen.
  final Widget? picture;

  /// What stands where there is no picture. Under one it is kept, not drawn and out of reach.
  final WidgetBuilder? ground;

  /// Whether the controls may go by themselves; null: they may. As it turns false they come back.
  final ValueListenable<bool>? mayHide;

  /// How long the controls stay, counted anew at each key, tap or move of the mouse.
  final Duration hideAfter;

  /// Lets the controls time out while a remote or keyboard has focus in them.
  /// A focused text field still keeps them shown.
  final bool hideWhileFocused;

  /// The controls, which come and go together; either may be null.
  final Widget? top, bottom;

  /// The lists by the key that [PictureLayers.open] takes.
  final Map<String, PictureList> lists;

  /// The app's keys, asked before [opens]. A focused control and a list that walks have the arrows, OK, Space and Tab
  /// before it.
  final FocusOnKeyEventCallback? onKey;

  /// The keys that show the controls while the picture has the focus; null: OK and the four arrows.
  final Set<LogicalKeyboardKey>? opens;

  /// The app's own over the picture, as a banner. A press passes through it to the picture, but to its buttons.
  final Widget? child;

  /// The part of the frame whose tap shows and hides the controls, by the frame's size; null: all of it.
  final Rect Function(Size size)? tapArea;

  /// Where the focus begins; null: in the controls where arrows steer, else on the picture.
  final PictureStart? start;

  /// Who has the pointer over a picture that is a platform view in a browser.
  final WebPointer webPointer;

  @override
  State<PictureFrame> createState() => _PictureFrameState();
}

bool _walks(LogicalKeyboardKey key) =>
    isOk(key) ||
    key == LogicalKeyboardKey.space ||
    key == LogicalKeyboardKey.tab ||
    key == LogicalKeyboardKey.arrowUp ||
    key == LogicalKeyboardKey.arrowDown ||
    key == LogicalKeyboardKey.arrowLeft ||
    key == LogicalKeyboardKey.arrowRight;

void _later(VoidCallback what) => WidgetsBinding.instance
  ..addPostFrameCallback((_) => what())
  ..ensureVisualUpdate();

/// How much of a dark bar's ground is its own over a picture, and how far beyond the bar it fades. The least that lets
/// the words of every look of caney's read over white.
const _veil = .89;
const _fade = 48.0;

final _edits = {
  LogicalKeyboardKey.backspace,
  LogicalKeyboardKey.delete,
  LogicalKeyboardKey.home,
  LogicalKeyboardKey.end,
};

class _PictureFrameState extends State<PictureFrame> implements OpenMenu {
  // A node with a handler of its own: where steering is not known, the first OK on the picture acts.
  // What the picture holds, as a platform view's own node over all of it, is no stop of the walk; it can
  // still be given the focus.
  final _picture = FocusNode(
    debugLabel: 'PictureFrame picture',
    skipTraversal: true,
    descendantsAreTraversable: false,
    onKeyEvent: (_, _) => KeyEventResult.ignored,
  );
  final _top = _group('top'),
      _bottom = _group('bottom'),
      _ground = _group('ground');
  final _lists = OwnKeysScopeNode(debugLabel: 'PictureFrame list');

  static FocusNode _group(String name) => FocusNode(
    debugLabel: 'PictureFrame $name',
    canRequestFocus: false,
    skipTraversal: true,
  );

  Timer? _timer;
  var _byKeys = false, _began = false;
  var _reader = false, _arrows = false, _front = true;

  /// Whether the steering is [Steering.automatic], and whether a key of [PictureFrame.opens] put the focus in the
  /// controls, with no pointer used since: Back then takes them, turned or not.
  var _turns = false, _keyed = false;
  ModalRoute<Object?>? _route;

  /// The bars a mouse is in, and the fingers that are down on them.
  final _over = <FocusNode>{};
  final _down = <int>{};

  /// Whether the focus has had a place in the frame, and whether a start found it covered or hidden.
  var _had = false, _missed = false;

  FocusNode? _lastControl, _before, _groundFocus;
  String? _wasOpen;

  /// Whether the list that is open has been among the lists: one that was, and is no more, closes.
  var _seen = false;
  var _wasShown = true;

  /// The list drawn, which stays while it goes away.
  String? _drawn;
  double _topHeight = 0, _bottomHeight = 0;

  /// How far each bar's ground fades on beyond it, as last built.
  double _topFade = 0, _bottomFade = 0;
  Size _listSize = Size.zero;

  PictureLayers get _layers => widget.layers;
  bool get _inControls => _top.hasFocus || _bottom.hasFocus;
  bool get _hasControls => widget.top != null || widget.bottom != null;
  // Over the ground they are there whatever the layers say.
  bool get _barsShown => widget.picture == null || _layers._shown;
  PictureList? get _list => widget.lists[_layers._open];

  @override
  void initState() {
    super.initState();
    _attach(_layers);
    widget.mayHide?.addListener(_may);
    FocusManager.instance.addListener(_focusMoved);
    HardwareKeyboard.instance.addHandler(_anyKey);
    _later(_begin);
  }

  void _attach(PictureLayers layers) {
    layers
      .._frame = this
      ..addListener(_changed);
    _wasShown = layers._shown;
    _wasOpen = layers._open;
    _seen = false;
  }

  void _detach(PictureLayers layers) {
    layers.removeListener(_changed);
    if (layers._frame == this) layers._frame = null;
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _arrows = byArrows(context);
    _turns = steeringTurns(context);
    _front = Visibility.of(context) && KeptAlive.shownOf(context);
    _route = ModalRoute.of(context);
    if (!_began) {
      _began = true;
      _byKeys = _arrows;
    }
    if (_front) _later(_regain);
    final reader = MediaQuery.accessibleNavigationOf(context);
    if (reader && !_reader) _later(_showIfThere);
    _reader = reader;
    _sync();
    _settle();
    _later(_cover);
  }

  @override
  void didUpdateWidget(PictureFrame old) {
    super.didUpdateWidget(old);
    if (old.layers != _layers) {
      _detach(old.layers);
      _attach(_layers);
    }
    if (old.mayHide != widget.mayHide) {
      old.mayHide?.removeListener(_may);
      widget.mayHide?.addListener(_may);
      if (widget.mayHide?.value == false) _later(_showIfThere);
    }
    if ((old.picture == null) != (widget.picture == null)) {
      _keyed = false;
      if (widget.picture != null) {
        _groundFocus = _ground.hasFocus
            ? FocusManager.instance.primaryFocus
            : null;
        _later(_begin);
      } else {
        _later(_backToGround);
      }
    }
    final open = _layers._open;
    if (open != null) {
      if (_list == null) {
        if (_seen) _later(() => _closeGone(open));
      } else if (!_seen) {
        _takeList();
      }
    }
    // A region that goes tells no exit.
    if (widget.top == null) _over.remove(_top);
    if (widget.bottom == null) _over.remove(_bottom);
    _sync();
    _settle();
    _later(_cover);
  }

  @override
  void dispose() {
    _timer?.cancel();
    _detach(_layers);
    widget.mayHide?.removeListener(_may);
    FocusManager.instance.removeListener(_focusMoved);
    HardwareKeyboard.instance.removeHandler(_anyKey);
    openMenus.remove(this);
    for (final node in [_picture, _top, _bottom, _ground, _lists]) {
      node.dispose();
    }
    super.dispose();
  }

  // Focus.

  void _begin() {
    if (!mounted) return;
    // Under a dialog or in a hidden tab the start waits: `_regain` comes to it.
    _missed = !_front || !inFront(_route);
    if (_missed) return;
    if (_layers._open != null) return _takeList();
    if (widget.picture == null) return;
    final start =
        widget.start ??
        (_arrows ? PictureStart.controls : PictureStart.picture);
    if (start == PictureStart.picture || !_hasControls) {
      _picture.requestFocus();
      return;
    }
    _layers.showControls();
    _later(() => _enterControls(shown: true));
  }

  /// Gives a control the focus: with [shown], at the start or by a key, one that asks for it by `autofocus`; else
  /// the one that had it last, else the first at the bottom, else at the top.
  void _enterControls({bool shown = false}) {
    if (!mounted) return;
    final all = [..._bottom.traversalDescendants, ..._top.traversalDescendants];
    final asked = shown ? all.where(asksFocus).firstOrNull : null;
    // The one that asks has it over another, as over the one the focus fell back to as the ground was hidden.
    if (asked == null && _inControls) return;
    final last = all.contains(_lastControl) ? _lastControl : null;
    (asked ?? last ?? all.firstOrNull ?? _picture).requestFocus();
  }

  void _backToGround() {
    if (!mounted) return;
    final to = _groundFocus;
    _groundFocus = null;
    if (to != null && (to.context?.mounted ?? false) && to.canRequestFocus) {
      to.requestFocus();
    }
  }

  void _takeList() {
    final id = _layers._open;
    final list = _list;
    if (list == null) return;
    _seen = true;
    if (!list.takesKeys) {
      if (_lists.hasFocus) _giveBack(keep: true);
      return;
    }
    _later(() {
      if (!mounted || _layers._open != id) return;
      if (!_lists.hasFocus) _lists.requestFocus();
      // After what the list itself asks for by `autofocus`, which takes the focus without scrolling to it.
      scheduleMicrotask(() {
        if (!mounted) return;
        if (list.walk && _lists.hasPrimaryFocus) {
          _lists.nextFocus();
          return;
        }
        final row = FocusManager.instance.primaryFocus;
        if (row != null && _lists.hasFocus && asksFocus(row)) reveal(row);
      });
    });
  }

  /// Gives the focus back to what had it before a list was opened.
  void _giveBack({bool keep = false}) {
    final to = _before;
    if (!keep) _before = null;
    if (!_lists.hasFocus) return;
    if (to != null && (to.context?.mounted ?? false) && to.canRequestFocus) {
      to.requestFocus();
    } else if (widget.picture != null) {
      _picture.requestFocus();
    }
  }

  void _closeGone(String id) {
    if (mounted && _layers._open == id && _list == null) _layers.close();
  }

  void _focusMoved() {
    if (_inControls) _lastControl = FocusManager.instance.primaryFocus;
    _had |=
        _inControls || _picture.hasFocus || _lists.hasFocus || _ground.hasFocus;
    _count();
    _later(_regain);
  }

  /// Makes up a start that was missed, and takes the focus back where what had it in the frame has gone: on a scope
  /// around the frame no key reaches it.
  void _regain() {
    if (!mounted || widget.picture == null || !_front || !inFront(_route)) {
      return;
    }
    if (_missed) return _begin();
    final now = FocusManager.instance.primaryFocus;
    if (!_had || now is! FocusScopeNode || !_picture.ancestors.contains(now)) {
      return;
    }
    if (_list?.takesKeys ?? false) {
      _takeList();
    } else if (_arrows && _layers._shown && _lastControl != null) {
      _enterControls();
    } else {
      _picture.requestFocus();
    }
  }

  // The layers.

  void _changed() {
    final open = _layers._open;
    if (open != _wasOpen) {
      final was = _wasOpen;
      _wasOpen = open;
      _seen = false;
      if (open == null) {
        _giveBack();
      } else {
        if (was == null) _before = FocusManager.instance.primaryFocus;
        _takeList();
      }
    }
    if (_layers._shown != _wasShown) {
      _wasShown = _layers._shown;
      _keyed &= _wasShown;
      if (!_wasShown && _inControls && widget.picture != null) {
        _picture.requestFocus();
      }
    }
    _sync();
    _count();
    _later(_cover);
    _redraw();
  }

  void _redraw() {
    if (!mounted) return;
    if (SchedulerBinding.instance.schedulerPhase ==
        SchedulerPhase.persistentCallbacks) {
      _later(_redraw);
    } else {
      setState(() {});
    }
  }

  void _showIfThere() {
    if (mounted) _layers.showControls();
  }

  void _may() {
    if (widget.mayHide!.value) return _count();
    _layers.showControls();
    _settle();
  }

  bool get _mayGo =>
      widget.picture != null &&
      _hasControls &&
      _layers._shown &&
      !_layers._held &&
      _layers._open == null &&
      (widget.mayHide?.value ?? true) &&
      !_reader &&
      // Under a dialog or a menu, which may have come from a control. Another frame is neither.
      inFront(_route) &&
      !openMenus.any(
        (menu) => menu is! _PictureFrameState && menu.route == _route,
      ) &&
      _over.isEmpty &&
      _down.isEmpty &&
      !(kIsWeb && widget.webPointer == WebPointer.picture) &&
      (!_inControls ||
          (widget.hideWhileFocused || !_byKeys) &&
              fieldOf(FocusManager.instance.primaryFocus) == null);

  /// Counts the controls' time anew: at something the person did, or a change of what holds them.
  void _count() {
    _timer?.cancel();
    _timer = null;
    _settle();
  }

  /// Starts or ends the count as it now may, and leaves one that runs: an app may build the frame at every second.
  void _settle() {
    if (!_mayGo) {
      _timer?.cancel();
      _timer = null;
    } else {
      _timer ??= Timer(widget.hideAfter, () {
        _timer = null;
        if (!mounted || !_mayGo) return;
        // A menu of Flutter's own tells nobody that it is open: it is asked again in a while.
        _menu() == null ? _layers.hideControls() : _settle();
      });
    }
  }

  /// A menu that is open in the controls or a list, Flutter's own or caney's. None of it need have the focus.
  MenuController? _menu() {
    MenuController? open;
    void look(Element element) {
      final menu = MenuController.maybeOf(element);
      if (menu != null && menu.isOpen) open ??= menu;
      if (open == null) element.visitChildren(look);
    }

    for (final node in [_top, _bottom, _lists]) {
      if (node.context case final Element at when at.mounted) {
        at.visitChildren(look);
      }
    }
    return open;
  }

  // Back and the keys.

  bool get _takes =>
      _front &&
      (_layers._open != null ||
          widget.picture != null &&
              (_arrows || _turns && _keyed) &&
              _hasControls &&
              _layers._shown &&
              !_layers._held);

  bool _back() {
    if (_menu() case final menu?) {
      menu.close();
      return true;
    }
    final open = _layers._open;
    if (open != null) {
      if (!(_list?.onBack?.call() ?? false)) _layers.close();
      return true;
    }
    if (!_takes) return false;
    _layers.hideControls();
    return true;
  }

  // As a menu of caney's, so that the system's Back is had before any `PopScope` hears of it. First in the list: a menu
  // is over what is here, and closes before it.
  void _sync() {
    final list = _list;
    _lists.ownsKeys = list != null && !list.walk && list.takesKeys;
    if (!_takes) {
      openMenus.remove(this);
    } else if (!openMenus.contains(this)) {
      openMenus.insert(0, this);
    }
  }

  @override
  ModalRoute<Object?>? get route => _route;

  // A step back in the frame is nearer to the content; a menu of Flutter's there is over it.
  @override
  bool get yields => _menu() == null && stepTakesBackWithin(context, _route);

  @override
  void close() => _back();

  // The last of what takes Back on this route has it: a menu over a frame, one frame of two. It is settled as the route
  // tells each, and done after.
  void _popRefused(bool popped, Object? result) {
    final last = openMenus.lastWhere(
      (menu) => menu.route == _route,
      orElse: () => this,
    );
    if (popped || last != this || yields) return;
    scheduleMicrotask(() => mounted ? _back() : null);
  }

  bool _anyKey(KeyEvent event) {
    _byKeys = true;
    _count();
    return false;
  }

  /// Whether a field has the focus and a use for the key, so that neither the app nor Back is asked: every key while it
  /// composes text, else what types or edits, and left and right while it has any.
  bool _fieldHas(KeyEvent event) {
    final value = fieldOf(FocusManager.instance.primaryFocus)?.textEditingValue;
    if (value == null) return false;
    if (value.composing.isValid && !value.composing.isCollapsed) return true;
    final key = event.logicalKey;
    if (key == LogicalKeyboardKey.arrowLeft ||
        key == LogicalKeyboardKey.arrowRight) {
      return value.text.isNotEmpty;
    }
    final types = event.character != null || key.keyLabel.length == 1;
    return _edits.contains(key) ||
        types && !isOk(key) && key != LogicalKeyboardKey.escape;
  }

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    final key = event.logicalKey;
    // Android's Back key: the frame hears the system's Back that follows it, where it has a use for one, and then
    // nothing above takes the key. See [androidBackKey].
    if (androidBackKey(key)) {
      return _takes
          ? KeyEventResult.skipRemainingHandlers
          : KeyEventResult.ignored;
    }
    if (_fieldHas(event)) return KeyEventResult.ignored;
    final onKey = widget.onKey;
    if (onKey != null &&
        (_picture.hasPrimaryFocus ||
            !_walks(key) ||
            _lists.hasFocus && !(_list?.walk ?? true))) {
      final answer = onKey(node, event);
      if (answer != KeyEventResult.ignored) return answer;
    }
    final keys = HardwareKeyboard.instance;
    if (event is! KeyDownEvent ||
        keys.isShiftPressed ||
        keys.isControlPressed ||
        keys.isAltPressed ||
        keys.isMetaPressed) {
      return KeyEventResult.ignored;
    }
    if (key == LogicalKeyboardKey.escape || key == LogicalKeyboardKey.goBack) {
      final browsers =
          kIsWeb &&
          key == LogicalKeyboardKey.escape &&
          (WindowFullscreen.of(context)?.value ?? false);
      if (browsers || !_takes || yields) return KeyEventResult.ignored;
      spendKey(event.physicalKey);
      _back();
      return KeyEventResult.handled;
    }
    final opens = widget.opens;
    if (_picture.hasPrimaryFocus &&
        _layers._open == null &&
        _hasControls &&
        (opens == null
            ? _walks(key) &&
                  key != LogicalKeyboardKey.tab &&
                  key != LogicalKeyboardKey.space
            : opens.contains(key))) {
      // What the press brings hears no more of it.
      spendKey(event.physicalKey);
      _setKeyed(true);
      _layers.showControls();
      _later(() => _enterControls(shown: true));
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  void _setKeyed(bool value) {
    if (_keyed == value) return;
    _keyed = value;
    _sync();
    _redraw();
  }

  // The pointer.

  void _tap(TapUpDetails tap) {
    final area = widget.tapArea;
    if (area != null && !area(context.size!).contains(tap.localPosition)) {
      return;
    }
    _layers._shown ? _layers.hideControls() : _layers.showControls();
  }

  void _touched(PointerEvent event) {
    _byKeys = false;
    _setKeyed(false);
    _count();
  }

  void _moved(PointerHoverEvent event) {
    if (widget.picture == null || event.delta == Offset.zero) return;
    _byKeys = false;
    _setKeyed(false);
    _layers.showControls();
  }

  // Drawing.

  void _cover() {
    if (!mounted) return;
    final shown = _barsShown;
    var top = shown && widget.top != null ? _topHeight + _topFade : 0.0;
    var bottom = shown && widget.bottom != null
        ? _bottomHeight + _bottomFade
        : 0.0;
    var left = 0.0, right = 0.0;
    final list = _list;
    if (list != null && list.edge != PictureEdge.all) {
      final ltr = Directionality.of(context) == TextDirection.ltr;
      switch (_edge(list, context.size!.width)) {
        case PictureEdge.top:
          top = math.max(top, _listSize.height);
        case PictureEdge.bottom:
          bottom = math.max(bottom, _listSize.height);
        case PictureEdge.start:
          ltr ? left = _listSize.width : right = _listSize.width;
        case PictureEdge.end:
          ltr ? right = _listSize.width : left = _listSize.width;
        case PictureEdge.all:
      }
    }
    // The lists and the bars stand on a keyboard that is up.
    if (bottom > 0) bottom += MediaQuery.viewInsetsOf(context).bottom;
    _layers._covered.value = EdgeInsets.fromLTRB(left, top, right, bottom);
  }

  static PictureEdge _edge(PictureList list, double width) =>
      list.edge != PictureEdge.all && width < const ShellBreakpoints().phone
      ? PictureEdge.bottom
      : list.edge;

  /// [child] over something of the frame's own that takes the pointer from a platform view that keeps it.
  Widget _caught(Widget child) =>
      kIsWeb &&
          widget.webPointer == WebPointer.picture &&
          widget.picture != null
      ? Stack(
          fit: StackFit.passthrough,
          children: [
            Positioned.fill(child: pictureCatch()),
            child,
          ],
        )
      : child;

  /// The side of the look for a part over the picture or over the ground.
  Widget _sided(Widget child, [PictureSide side = PictureSide.overPicture]) =>
      LookSideOf(
        brightness: side == PictureSide.overPicture && widget.picture != null
            ? Brightness.dark
            : null,
        child: child,
      );

  /// The bars as they were last built while not shown, with all of the frame's widget that went into them: the same
  /// instance again is not built again.
  final _away = <FocusNode, ((Widget, WebPointer), Widget)>{};

  Widget _bar(
    Widget? bar,
    FocusNode node, {
    required bool top,
    required ValueChanged<double> onHeight,
  }) {
    if (bar == null) {
      _away.remove(node);
      return const SizedBox.shrink();
    }
    final from = (bar, widget.webPointer);
    final away = _away[node];
    if (!_barsShown && away != null && away.$1 == from) return away.$2;
    void press(PointerEvent event, {required bool down}) {
      down ? _down.add(event.pointer) : _down.remove(event.pointer);
      _count();
    }

    final built = _Comes(
      shown: _barsShown,
      from: Offset(0, top ? -1 : 1),
      child: _sided(
        _caught(
          _Sized(
            onSize: (size) {
              onHeight(size.height);
              _later(_cover);
            },
            child: Listener(
              behavior: HitTestBehavior.opaque,
              onPointerDown: (event) => press(event, down: true),
              onPointerUp: (event) => press(event, down: false),
              onPointerCancel: (event) => press(event, down: false),
              child: MouseRegion(
                onEnter: (_) {
                  _over.add(node);
                  _count();
                },
                onExit: (_) {
                  _over.remove(node);
                  _count();
                },
                child: Focus(
                  focusNode: node,
                  includeSemantics: false,
                  child: Builder(
                    builder: (context) => _grounded(
                      context,
                      top: top,
                      child: SingleChildScrollView(
                        primary: false,
                        reverse: !top,
                        child: SafeArea(top: top, bottom: !top, child: bar),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
    if (_barsShown) {
      _away.remove(node);
    } else {
      _away[node] = (from, built);
    }
    return built;
  }

  /// A bar's ground, to the edges, as a list's: its words are read over a picture of any colour. A dark one lets the
  /// picture through a little and fades into it beyond the bar, where no contrast is asked for.
  Widget _grounded(
    BuildContext context, {
    required bool top,
    required Widget child,
  }) {
    final theme = Theme.of(context);
    final veiled =
        widget.picture != null &&
        theme.brightness == Brightness.dark &&
        !MediaQuery.highContrastOf(context) &&
        !(theme.extension<LookInForce>()?.highContrast ?? false);
    final fade = veiled ? _fade : 0.0;
    if (fade != (top ? _topFade : _bottomFade)) {
      top ? _topFade = fade : _bottomFade = fade;
      _later(_cover);
    }
    final raised = LookTokens.of(context).raised;
    final color = veiled ? raised.withValues(alpha: _veil) : raised;
    return Stack(
      clipBehavior: Clip.none,
      fit: StackFit.passthrough,
      children: [
        Material(color: color, child: child),
        // Outside the bar's size, so that no press is taken there.
        if (veiled)
          Positioned(
            left: 0,
            right: 0,
            top: top ? null : -_fade,
            bottom: top ? -_fade : null,
            height: _fade,
            child: DecoratedBox(
              decoration: BoxDecoration(
                gradient: LinearGradient(
                  begin: top ? Alignment.topCenter : Alignment.bottomCenter,
                  end: top ? Alignment.bottomCenter : Alignment.topCenter,
                  colors: [color, color.withValues(alpha: 0)],
                ),
              ),
            ),
          ),
      ],
    );
  }

  // The top one has half the height at most, the bottom one what that leaves.
  Widget _bars() => LayoutBuilder(
    builder: (context, room) => Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisAlignment: MainAxisAlignment.spaceBetween,
      children: [
        ConstrainedBox(
          constraints: BoxConstraints(maxHeight: room.maxHeight / 2),
          child: _bar(
            widget.top,
            _top,
            top: true,
            onHeight: (height) => _topHeight = height,
          ),
        ),
        Flexible(
          child: _bar(
            widget.bottom,
            _bottom,
            top: false,
            onHeight: (height) => _bottomHeight = height,
          ),
        ),
      ],
    ),
  );

  Widget _pictureLayer(Widget picture) {
    final hidden = !_layers._shown && _hasControls;
    return Semantics(
      container: hidden,
      explicitChildNodes: hidden,
      button: hidden ? true : null,
      label: hidden ? ShellWords.of(context).showControls : null,
      onTap: hidden ? _layers.showControls : null,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        excludeFromSemantics: true,
        onTapUp: _tap,
        child: Focus(
          focusNode: _picture,
          includeSemantics: false,
          child: Stack(
            fit: StackFit.expand,
            children: [
              RepaintBoundary(child: picture),
              if (kIsWeb && widget.webPointer == WebPointer.frame)
                pictureCatch(),
            ],
          ),
        ),
      ),
    );
  }

  Widget _listLayer() {
    final open = _list == null ? null : _layers._open;
    if (open != null) _drawn = open;
    final id = _drawn;
    final list = widget.lists[id];
    if (id == null || list == null) return const SizedBox.shrink();
    final shown = id == open;
    final layer = LayoutBuilder(
      builder: (context, room) {
        final edge = _edge(list, room.maxWidth);
        final sheet =
            edge == PictureEdge.bottom &&
            room.maxWidth < const ShellBreakpoints().phone;
        final ltr = Directionality.of(context) == TextDirection.ltr;
        final side = edge == PictureEdge.start || edge == PictureEdge.end;
        final left = (edge == PictureEdge.start) == ltr;
        final padding = MediaQuery.paddingOf(context);
        final whole =
            list.fillsNarrow &&
            room.maxWidth < const ShellBreakpoints().compact;
        final width = whole
            ? room.maxWidth
            : math.min(
                room.maxWidth,
                360 + (left ? padding.left : padding.right),
              );
        Widget body = Builder(builder: list.builder);
        if (list.scrolls) {
          body = SingleChildScrollView(primary: false, child: body);
        }
        Widget panel = _sided(
          _caught(
            Builder(
              builder: (context) => Material(
                color: LookTokens.of(context).raised,
                child: SafeArea(
                  left: !side || left || whole,
                  right: !side || !left || whole,
                  top: edge != PictureEdge.bottom,
                  bottom: edge != PictureEdge.top,
                  // The edges it does not reach are none of its content's.
                  child: MediaQuery.removePadding(
                    context: context,
                    removeLeft: true,
                    removeTop: true,
                    removeRight: true,
                    removeBottom: true,
                    child: sheet ? _Pulled(body: body) : body,
                  ),
                ),
              ),
            ),
          ),
          list.side,
        );
        panel = _Sized(
          onSize: (size) {
            _listSize = size;
            _later(_cover);
          },
          child: panel,
        );
        if (sheet) {
          panel = _Drag(shown: shown, onClose: _layers.close, child: panel);
        }
        panel = ExcludeFocus(
          excluding: !list.takesKeys,
          child: FocusScope(node: _lists, child: panel),
        );
        if (!list.walk) {
          panel = Actions(
            actions: {DirectionalFocusIntent: DoNothingAction()},
            child: panel,
          );
        }
        return Align(
          alignment: switch (edge) {
            PictureEdge.top => Alignment.topCenter,
            PictureEdge.bottom => Alignment.bottomCenter,
            PictureEdge.all => Alignment.center,
            _ => left ? Alignment.centerLeft : Alignment.centerRight,
          },
          child: ConstrainedBox(
            constraints: switch (edge) {
              PictureEdge.all => BoxConstraints.tight(room.biggest),
              PictureEdge.top || PictureEdge.bottom => BoxConstraints(
                minWidth: room.maxWidth,
                maxHeight: room.maxHeight * .7,
              ),
              _ => BoxConstraints.tightFor(
                width: width,
                height: room.maxHeight,
              ),
            },
            child: _Comes(
              key: ValueKey(id),
              shown: shown,
              arrives: true,
              from: switch (edge) {
                PictureEdge.top => const Offset(0, -1),
                PictureEdge.bottom => const Offset(0, 1),
                PictureEdge.all => const Offset(0, .05),
                _ => Offset(left ? -1 : 1, 0),
              },
              onGone: () {
                if (!mounted || _layers._open == id) return;
                setState(() => _drawn = null);
              },
              child: panel,
            ),
          ),
        );
      },
    );
    if (!list.takesKeys) return layer;
    return IgnorePointer(
      ignoring: !shown,
      child: BlockSemantics(
        blocking: shown,
        child: Stack(
          fit: StackFit.expand,
          children: [
            Semantics(
              container: true,
              button: true,
              label: ShellWords.of(context).closeDialog,
              onTap: _layers.close,
              child: _caught(
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  excludeFromSemantics: true,
                  onTap: _layers.close,
                  child: const SizedBox.expand(),
                ),
              ),
            ),
            layer,
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final picture = widget.picture;
    final ground = widget.ground;
    return EscapeLeaves(
      child: PopScope<Object?>(
        canPop: !_takes,
        onPopInvokedWithResult: _popRefused,
        child: Focus(
          canRequestFocus: false,
          skipTraversal: true,
          includeSemantics: false,
          onKeyEvent: _key,
          child: Listener(
            behavior: HitTestBehavior.translucent,
            onPointerDown: _touched,
            onPointerUp: _touched,
            onPointerHover: _moved,
            child: Stack(
              fit: StackFit.expand,
              // Each in its place whether it is there or not, so that none is made anew as another comes.
              children: [
                if (ground == null)
                  const SizedBox.shrink()
                else
                  Focus(
                    focusNode: _ground,
                    includeSemantics: false,
                    child: KeptAlive(
                      shown: picture == null,
                      child: Builder(builder: ground),
                    ),
                  ),
                picture == null
                    ? const SizedBox.shrink()
                    : _pictureLayer(picture),
                _Through(child: widget.child ?? const SizedBox.shrink()),
                Padding(
                  padding: EdgeInsets.only(
                    bottom: MediaQuery.viewInsetsOf(context).bottom,
                  ),
                  child: Stack(
                    fit: StackFit.expand,
                    children: [_bars(), _listLayer()],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// A layer that slides and fades in and out, at once where motion is reduced. While it is away it is not drawn and out
/// of reach, and keeps its state.
class _Comes extends StatefulWidget {
  const _Comes({
    super.key,
    required this.shown,
    required this.from,
    this.arrives = false,
    this.onGone,
    required this.child,
  });

  final bool shown;

  /// Where it comes from, in its own size.
  final Offset from;

  /// Whether it comes in when it is first built.
  final bool arrives;

  final VoidCallback? onGone;
  final Widget child;

  @override
  State<_Comes> createState() => _ComesState();
}

class _ComesState extends State<_Comes> with SingleTickerProviderStateMixin {
  late final _at = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 160),
    value: widget.shown && !widget.arrives ? 1 : 0,
  )..addStatusListener(_status);
  late final _eased = CurvedAnimation(parent: _at, curve: Curves.easeOut);
  var _still = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _still = MediaQuery.disableAnimationsOf(context);
    _go();
  }

  @override
  void didUpdateWidget(_Comes old) {
    super.didUpdateWidget(old);
    if (widget.shown != old.shown) _go();
  }

  @override
  void dispose() {
    _eased.dispose();
    _at.dispose();
    super.dispose();
  }

  void _go() {
    final to = widget.shown ? 1.0 : 0.0;
    if (_still) {
      _at.value = to;
    } else if (widget.shown) {
      _at.forward();
    } else {
      _at.reverse();
    }
  }

  void _status(AnimationStatus status) {
    if (status == AnimationStatus.dismissed && !widget.shown) {
      if (widget.onGone case final gone?) _later(gone);
    }
  }

  @override
  Widget build(BuildContext context) => IgnorePointer(
    ignoring: !widget.shown,
    child: ExcludeFocus(
      excluding: !widget.shown,
      child: ExcludeSemantics(
        excluding: !widget.shown,
        child: FadeTransition(
          opacity: _eased,
          child: SlideTransition(
            position: _still
                ? const AlwaysStoppedAnimation(Offset.zero)
                : Tween(begin: widget.from, end: Offset.zero).animate(_eased),
            child: TickerMode(enabled: widget.shown, child: widget.child),
          ),
        ),
      ),
    ),
  );
}

/// A sheet's content under the mark that says it can be pulled down.
class _Pulled extends StatelessWidget {
  const _Pulled({required this.body});

  final Widget body;

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      SizedBox(
        height: 20,
        child: Center(
          child: DecoratedBox(
            decoration: BoxDecoration(
              color: Theme.of(context).colorScheme.outline,
              borderRadius: BorderRadius.circular(2),
            ),
            child: const SizedBox(width: 32, height: 4),
          ),
        ),
      ),
      Flexible(child: body),
    ],
  );
}

/// Follows a finger that pulls [child] down, and closes it once pulled far or fast.
class _Drag extends StatefulWidget {
  const _Drag({
    required this.shown,
    required this.onClose,
    required this.child,
  });

  final bool shown;
  final VoidCallback onClose;
  final Widget child;

  @override
  State<_Drag> createState() => _DragState();
}

class _DragState extends State<_Drag> {
  var _pulled = 0.0;

  @override
  void didUpdateWidget(_Drag old) {
    super.didUpdateWidget(old);
    // Opened again as it went: it comes back to its place.
    if (widget.shown && !old.shown) _pulled = 0;
  }

  @override
  Widget build(BuildContext context) => GestureDetector(
    excludeFromSemantics: true,
    onVerticalDragUpdate: (drag) =>
        setState(() => _pulled = math.max(0, _pulled + drag.delta.dy)),
    onVerticalDragEnd: (drag) {
      if (_pulled > context.size!.height / 3 || drag.primaryVelocity! > 700) {
        widget.onClose();
      } else {
        setState(() => _pulled = 0);
      }
    },
    onVerticalDragCancel: () => setState(() => _pulled = 0),
    child: Transform.translate(offset: Offset(0, _pulled), child: widget.child),
  );
}

/// Tells the size of [child] each time it changes, as it is laid out.
class _Sized extends SingleChildRenderObjectWidget {
  const _Sized({required this.onSize, required super.child});

  final ValueChanged<Size> onSize;

  @override
  RenderObject createRenderObject(BuildContext context) => _RenderSized(onSize);

  @override
  void updateRenderObject(BuildContext context, _RenderSized renderObject) =>
      renderObject.onSize = onSize;
}

class _RenderSized extends RenderProxyBox {
  _RenderSized(this.onSize);

  ValueChanged<Size> onSize;
  Size? _told;

  @override
  void performLayout() {
    super.performLayout();
    if (size != _told) onSize(_told = size);
  }
}

/// Lets a press through to what lies under [child], which hears it too where it is in the way.
class _Through extends SingleChildRenderObjectWidget {
  const _Through({required super.child});

  @override
  RenderObject createRenderObject(BuildContext context) => _RenderThrough();
}

class _RenderThrough extends RenderProxyBox {
  @override
  bool hitTest(BoxHitTestResult result, {required Offset position}) {
    super.hitTest(result, position: position);
    return false;
  }
}
