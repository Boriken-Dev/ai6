import 'dart:async';

import 'package:cupertino_ui/cupertino_ui.dart'
    show
        cupertinoDesktopTextSelectionHandleControls,
        cupertinoTextSelectionHandleControls;
import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:material_ui/material_ui.dart'
    show
        AdaptiveTextSelectionToolbar,
        MaterialLocalizations,
        TextMagnifier,
        Theme,
        desktopTextSelectionHandleControls,
        materialTextSelectionHandleControls;

import '../files/calls.dart' show copyText;
import '../text_marks.dart';
import '../web/browser_menu.dart';
import 'reach.dart';

/// The text in [child] can be selected and copied, as in every part of caney's own.
///
/// For what is outside them: a route of the app's, a window's `builder`. It goes below the app's `Navigator`.
class SelectableTextArea extends StatelessWidget {
  const SelectableTextArea({super.key, required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context) => PartText(child: child);
}

/// A part of caney's own. Not [selectable]: no text in it is selected. [apart]: a selection of its own inside another part.
class PartText extends StatefulWidget {
  const PartText({
    super.key,
    this.selectable = true,
    this.apart = false,
    required this.child,
  });

  final bool selectable;
  final bool apart;
  final Widget child;

  @override
  State<PartText> createState() => _PartTextState();
}

class _PartTextState extends State<PartText> {
  // Keeps the child's state where a region comes or goes around it.
  final _child = GlobalKey(debugLabel: 'text part');
  bool _had = false;

  @override
  Widget build(BuildContext context) {
    // True inside a part, false where a part said not, null outside them.
    final above = context
        .dependOnInheritedWidgetOfExactType<_Said>()
        ?.selectable;
    final child = KeyedSubtree(key: _child, child: widget.child);
    if (!widget.selectable) {
      return _Said(
        selectable: false,
        child: above == true
            ? SelectionContainer.disabled(child: child)
            : child,
      );
    }
    if (above != null && !(above && widget.apart)) return child;
    // Lazy rows can still hold the area's selection registrar when steering changes.
    if (byArrows(context) && !_had && !steeringTurns(context)) return child;
    // Inside an area of the app's own, or one it turned off.
    if (above == null) {
      final around = context
          .findAncestorWidgetOfExactType<SelectionContainer>();
      if (around != null) return child;
    } else if (context
            .findAncestorWidgetOfExactType<SelectionContainer>()
            ?.delegate ==
        null) {
      return child;
    }
    if (Overlay.maybeOf(context) == null ||
        Localizations.of<MaterialLocalizations>(
              context,
              MaterialLocalizations,
            ) ==
            null) {
      return child;
    }
    _had = true;
    return _Said(selectable: true, child: _Area(child: child));
  }
}

/// Where [off], no part below has text that can be selected.
class PartsOff extends StatelessWidget {
  const PartsOff({super.key, required this.off, required this.child});

  final bool off;
  final Widget child;

  @override
  Widget build(BuildContext context) => _Said(
    selectable: off
        ? false
        : context.dependOnInheritedWidgetOfExactType<_Said>()?.selectable,
    child: child,
  );
}

class _Said extends InheritedWidget {
  const _Said({required this.selectable, required super.child});

  final bool? selectable;

  @override
  bool updateShouldNotify(_Said old) => old.selectable != selectable;
}

/// What a pointer came down on, or is over.
class _Press {
  _Press({
    this.origin = Offset.zero,
    this.at = Offset.zero,
    this.kind,
    this.button,
  });

  /// Where it came down, in the view and in the area.
  final Offset origin, at;
  final PointerDeviceKind? kind;
  final int? button;

  /// A button, a field, a view, what is carried: the area takes nothing of it.
  bool blocked = false, field = false;

  /// A row, a card: a press on it is its own.
  bool pressed = false;
  bool words = false;
  bool menu = false;

  /// Further than a press goes: a drag from here on, the first of which [sent] says was passed on.
  bool moved = false, sent = false;

  /// A finger's hold selected.
  bool held = false;
  bool up = false;
  VoidCallback? keys;

  bool get mouse => kind == PointerDeviceKind.mouse;
}

class _Area extends StatefulWidget {
  const _Area({required this.child});

  final Widget child;

  @override
  State<_Area> createState() => _AreaState();
}

class _AreaState extends State<_Area> {
  /// The area of each view that has a selection, or had the last one.
  static final _holders = <int, _AreaState>{};

  // Never focused itself: Flutter's region asks for the focus at any press.
  final _region = FocusNode(
    debugLabel: 'text area',
    skipTraversal: true,
    canRequestFocus: false,
  );
  // A point where the person pressed, so that the arrows and Tab go on from there.
  final _keys = FocusNode(debugLabel: 'text keys', skipTraversal: true);
  final _at = ValueNotifier(Offset.zero);
  final _state = GlobalKey<_RegionState>();
  final _content = GlobalKey(debugLabel: 'text of an area');
  late final _gathered = _Gathered(_unseen);
  final _presses = <int, _Press>{};
  final _cursor = ValueNotifier<MouseCursor>(MouseCursor.defer);

  /// Where Flutter's region's own actions are found.
  BuildContext? _below;
  int? _view;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final view = View.of(context).viewId;
    // A part that moved to another window holds nothing in the one it left.
    if (view != _view && _holders[_view] == this) _holders.remove(_view);
    _view = view;
  }

  @override
  void dispose() {
    if (_holders[_view] == this) _holders.remove(_view);
    _region.dispose();
    _keys.dispose();
    _at.dispose();
    _cursor.dispose();
    _gathered.dispose();
    super.dispose();
  }

  bool _unseen(Selectable selectable) {
    final root = _content.currentContext?.findRenderObject();
    if (root == null || selectable is! State) return false;
    final at = (selectable as State).context;
    final object = at.mounted ? at.findRenderObject() : null;
    return object != null && (!Visibility.of(at) || _hidden(object, root));
  }

  /// What is selected, a line for each row and a tab between what stands apart in one.
  String _text() {
    final content = _content.currentContext;
    if (content == null) return '';
    final pieces = <_Piece>[];
    _gather(_gathered, content, content.findRenderObject()!, pieces);
    return _inLines(pieces);
  }

  /// The selected pieces of [delegate], which stands at [at], in the order it holds them: the order they are copied in.
  void _gather(
    MultiSelectableSelectionContainerDelegate delegate,
    BuildContext at,
    RenderObject root,
    List<_Piece> into,
  ) {
    final within = at.findRenderObject()!;
    for (final each in delegate.selectables) {
      final text = each.getSelectedContent()?.plainText ?? '';
      if (text.isEmpty) continue;
      if (each case State(
        widget: SelectionContainer(
          delegate: final MultiSelectableSelectionContainerDelegate inner,
        ),
        :final context,
      )) {
        if (_unseen(each)) continue;
        // One that says other words than what is in it has, as an app's own may, is taken at its word.
        if (_joined(inner) == text) {
          _gather(inner, context, root, into);
          continue;
        }
      }
      final found = each is RenderObject
          ? null
          : _richTextOf(each, delegate, at, within);
      final of = switch (each) {
        final RenderObject it => it,
        _ => found?.findRenderObject() ?? within,
      };
      if (_hidden(of, root) || found != null && !Visibility.of(found)) continue;
      into.add((
        of: of,
        box: of is RenderParagraph
            ? of.paintBounds
            : MatrixUtils.transformRect(
                each.getTransformTo(of),
                each.boundingBoxes.reduce((a, b) => a.expandToInclude(b)),
              ),
        text: text,
        direction: (found ?? at)
            .getInheritedWidgetOfExactType<Directionality>()
            ?.textDirection,
      ));
    }
  }

  static String _joined(MultiSelectableSelectionContainerDelegate of) => of
      .selectables
      .map((each) => each.getSelectedContent()?.plainText ?? '')
      .join();

  /// The `RichText` that [piece] is of, which registered with [by] and says nowhere where it is: found under [at] by
  /// where it stands in [within].
  static Element? _richTextOf(
    Selectable piece,
    SelectionRegistrar by,
    BuildContext at,
    RenderObject within,
  ) {
    final stands = piece.getTransformTo(within);
    Element? found;
    void visit(Element element) {
      if (found != null) return;
      if (element
          case RenderObjectElement(renderObject: final RenderParagraph it)
          when identical(it.registrar, by) &&
              it.getTransformTo(within) == stands) {
        found = element;
      } else {
        element.visitChildren(visit);
      }
    }

    at.visitChildElements(visit);
    return found;
  }

  void _copy() {
    final text = _text();
    // Through the view's own window, which is where a browser counts the key or the press.
    if (text.isNotEmpty) unawaited(copyText(context, text));
  }

  void _clear() {
    _state.currentState
      ?..clearSelection()
      ..hideToolbar();
  }

  /// What is at [at] of the area. [carried]: what is dragged about by itself is looked for too, and left alone.
  _Press _found(
    Offset at, {
    Offset origin = Offset.zero,
    PointerDeviceKind? kind,
    int? button,
    bool carried = false,
  }) {
    final press = _Press(origin: origin, at: at, kind: kind, button: button);
    final box = _content.currentContext?.findRenderObject();
    if (box is! RenderBox) return press;
    final hit = BoxHitTestResult();
    box.hitTest(hit, position: at);
    for (final entry in hit.path) {
      switch (entry.target) {
        case RenderMetaData(:final TextMark metaData):
          metaData == TextMark.menu ? press.menu = true : press.blocked = true;
        case RenderMetaData(:final TakesKeys metaData):
          press.keys ??= metaData.take;
        case RenderEditable():
          press.blocked = press.field = true;
        case PlatformViewRenderBox() ||
            TextureBox() ||
            RenderAndroidView() ||
            RenderUiKitView() ||
            RenderAppKitView():
          press.blocked = true;
        case RenderParagraph(registrar: final SelectionRegistrar _):
          press.words = true;
        case RenderSemanticsAnnotations(:final properties):
          // A button of Material's says whether it is on and never that it is selected, as a row does.
          if (properties.button == true &&
              properties.enabled != null &&
              properties.selected == null) {
            press.blocked = true;
          } else if (properties.onTap != null) {
            press.pressed = true;
          }
        case RenderSemanticsGestureHandler(onTap: final GestureTapCallback _):
          press.pressed = true;
        case RenderMouseRegion(cursor: final cursor)
            when cursor == SystemMouseCursors.click ||
                cursor == SystemMouseCursors.grab:
          press.pressed = true;
        default:
      }
    }
    // Alone, it starts at the press itself: a second claim would hold it back.
    if (carried && press.words && !press.blocked) {
      press.blocked = _dragged({for (final entry in hit.path) entry.target});
    }
    return press;
  }

  void _down(PointerDownEvent event) {
    _presses.removeWhere((_, press) => press.up);
    final press = _presses[event.pointer] = _found(
      event.localPosition,
      origin: event.position,
      kind: event.kind,
      button: event.buttons,
      carried: true,
    );
    // What is typed in a field has its own selection, and there is one at a time.
    if (press.field) _clear();
    if (press.blocked) return;
    final view = View.of(context).viewId;
    final holder = _holders[view];
    if (holder != this) {
      holder?._clear();
      _holders[view] = this;
    }
    if (kIsWeb && event.buttons & kSecondaryButton != 0 && !press.menu) {
      final text = _text();
      if (text.isNotEmpty) {
        offerCopyToBrowserMenu(context, event.position, text);
      }
    }
  }

  /// Whether something [under] the pointer is carried or dragged about by itself: no render object says it.
  bool _dragged(Set<HitTestTarget> under) {
    var found = false;
    void visit(Element element) {
      if (found) return;
      if (element is RenderObjectElement &&
          element.renderObject is RenderBox &&
          !under.contains(element.renderObject)) {
        return;
      }
      // A `GestureDetector` that pans or zooms is one of these, and so is what an `InteractiveViewer` is made of.
      found = switch (element.widget) {
        Draggable<Object>() => true,
        RawGestureDetector(:final gestures) =>
          gestures.containsKey(PanGestureRecognizer) ||
              gestures.containsKey(ScaleGestureRecognizer),
        _ => false,
      };
      if (!found) element.visitChildren(visit);
    }

    _content.currentContext?.visitChildElements(visit);
    return found;
  }

  void _move(PointerMoveEvent event) {
    final press = _presses[event.pointer];
    if (press == null || press.moved) return;
    final slop = press.mouse && !press.pressed
        ? kPrecisePointerPanSlop
        : kTouchSlop;
    press.moved = (event.position - press.origin).distance > slop;
  }

  /// A press that went nowhere. No recognizer is asked: the app's taps are its own.
  void _up(PointerEvent event) {
    final press = _presses[event.pointer]?..up = true;
    if (event is! PointerUpEvent ||
        press == null ||
        press.button != kPrimaryButton ||
        press.moved ||
        press.pressed ||
        press.blocked ||
        press.held) {
      return;
    }
    if (press.mouse && press.words) {
      _takeKeys(press);
    } else if (!press.mouse || !HardwareKeyboard.instance.isShiftPressed) {
      _clear();
    }
  }

  void _hover(PointerHoverEvent event) {
    final over = _found(event.localPosition);
    _cursor.value = over.words && !over.pressed && !over.blocked
        ? SystemMouseCursors.text
        : MouseCursor.defer;
  }

  /// Whether a detector of the app's around this part has a use for the right button: the menu is not ours then.
  bool _rightWanted() {
    var wanted = false;
    context.visitAncestorElements((element) {
      wanted = switch (element.widget) {
        final GestureDetector it =>
          it.onSecondaryTap != null ||
              it.onSecondaryTapDown != null ||
              it.onSecondaryTapUp != null ||
              it.onSecondaryLongPress != null ||
              it.onSecondaryLongPressStart != null,
        _ => false,
      };
      return !wanted;
    });
    return wanted;
  }

  /// The keys come here, for the person is in this part: from a field elsewhere too, as in a browser.
  void _takeKeys(_Press press) {
    if (press.keys case final take?) return take();
    final focus = FocusManager.instance.primaryFocus;
    // What has the keys inside this part keeps them.
    if (_region.hasFocus && !_keys.hasPrimaryFocus && !_typing(focus)) return;
    _at.value = press.at;
    _keys.requestFocus();
  }

  void _takeIfSelected(_Press? press) {
    if (press != null && _selected) _takeKeys(press);
  }

  static bool _typing(FocusNode? focus) =>
      focus?.context?.findAncestorStateOfType<EditableTextState>() != null;

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent || _typing(FocusManager.instance.primaryFocus)) {
      return KeyEventResult.ignored;
    }
    final keyboard = HardwareKeyboard.instance;
    final apple =
        defaultTargetPlatform == TargetPlatform.macOS ||
        defaultTargetPlatform == TargetPlatform.iOS;
    final held = apple ? keyboard.isMetaPressed : keyboard.isControlPressed;
    if (!held ||
        keyboard.isAltPressed ||
        keyboard.isShiftPressed ||
        event.logicalKey != LogicalKeyboardKey.keyC &&
            (apple || event.logicalKey != LogicalKeyboardKey.insert)) {
      return KeyEventResult.ignored;
    }
    if (_text().isEmpty) return KeyEventResult.ignored;
    _copy();
    return KeyEventResult.handled;
  }

  bool get _selected =>
      _gathered.getSelectedContent()?.plainText.isNotEmpty ?? false;

  void _regions<T extends Intent>(T intent) {
    final below = _below;
    if (below != null && below.mounted) Actions.maybeInvoke<T>(below, intent);
  }

  /// A caret's key that moves nothing goes on to whoever wants it: the arrows scroll and go from control to control.
  _Passed<T> _caret<T extends DirectionalCaretMovementIntent>() => _Passed<T>(
    (intent) => !intent.collapseSelection && _selected,
    _regions<T>,
  );

  late final _actions = <Type, Action<Intent>>{
    CopySelectionTextIntent: _Passed<CopySelectionTextIntent>(
      (_) => _selected,
      (_) => _copy(),
    ),
    ExtendSelectionByCharacterIntent:
        _caret<ExtendSelectionByCharacterIntent>(),
    ExtendSelectionToNextWordBoundaryIntent:
        _caret<ExtendSelectionToNextWordBoundaryIntent>(),
    ExtendSelectionToLineBreakIntent:
        _caret<ExtendSelectionToLineBreakIntent>(),
    // Of every caret intent, as the action a field gives for it: Flutter casts that one to this one's type.
    ExtendSelectionVerticallyToAdjacentLineIntent:
        _caret<DirectionalCaretMovementIntent>(),
    ExtendSelectionToDocumentBoundaryIntent:
        _caret<ExtendSelectionToDocumentBoundaryIntent>(),
  };

  // Flutter builds the menu with the themes of the overlay it is in: under a theme of the text's own, as a
  // `LookSideOf`, the menu is that theme's.
  Widget _toolbar(BuildContext context, SelectableRegionState region) =>
      InheritedTheme.captureAll(
        this.context,
        AdaptiveTextSelectionToolbar.buttonItems(
          anchors: region.contextMenuAnchors,
          buttonItems: [
            for (final item in region.contextMenuButtonItems)
              item.type == ContextMenuButtonType.copy
                  ? item.copyWith(
                      onPressed: () {
                        _copy();
                        region.hideToolbar();
                        if (defaultTargetPlatform == TargetPlatform.android) {
                          region.clearSelection();
                        }
                      },
                    )
                  : item,
          ],
        ),
      );

  @override
  Widget build(BuildContext context) => _Region(
    key: _state,
    area: this,
    focusNode: _region,
    selectionControls: switch (Theme.of(context).platform) {
      TargetPlatform.android ||
      TargetPlatform.fuchsia => materialTextSelectionHandleControls,
      TargetPlatform.linux ||
      TargetPlatform.windows => desktopTextSelectionHandleControls,
      TargetPlatform.iOS => cupertinoTextSelectionHandleControls,
      TargetPlatform.macOS => cupertinoDesktopTextSelectionHandleControls,
    },
    magnifierConfiguration: TextMagnifier.adaptiveMagnifierConfiguration,
    contextMenuBuilder: _toolbar,
    child: Builder(
      builder: (below) {
        _below = below;
        return Actions(
          actions: _actions,
          child: Focus(
            canRequestFocus: false,
            skipTraversal: true,
            includeSemantics: false,
            onKeyEvent: _key,
            child: ValueListenableBuilder(
              valueListenable: _cursor,
              builder: (context, cursor, child) => MouseRegion(
                cursor: cursor,
                hitTestBehavior: HitTestBehavior.deferToChild,
                onHover: _hover,
                child: child,
              ),
              child: Listener(
                behavior: HitTestBehavior.translucent,
                onPointerDown: _down,
                onPointerMove: _move,
                onPointerUp: _up,
                onPointerCancel: _up,
                child: MetaData(
                  metaData: TextMark.area,
                  behavior: HitTestBehavior.translucent,
                  child: Stack(
                    fit: StackFit.passthrough,
                    clipBehavior: Clip.none,
                    children: [
                      KeyedSubtree(
                        key: _content,
                        child: SelectionContainer(
                          delegate: _gathered,
                          // The caret of text is the area's to show: over a card the pointer is the card's.
                          child: DefaultSelectionStyle.merge(
                            mouseCursor: MouseCursor.defer,
                            child: widget.child,
                          ),
                        ),
                      ),
                      ValueListenableBuilder(
                        valueListenable: _at,
                        builder: (context, at, keys) => Positioned(
                          left: at.dx,
                          top: at.dy,
                          width: 1,
                          height: 1,
                          child: keys!,
                        ),
                        child: Focus.withExternalFocusNode(
                          focusNode: _keys,
                          includeSemantics: false,
                          child: const SizedBox(),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        );
      },
    ),
  );
}

/// What the region holds, one container further from it than what a `SelectionArea` holds.
class _Gathered extends StaticSelectionContainerDelegate {
  _Gathered(this.unseen);

  final bool Function(Selectable selectable) unseen;

  /// Out of sight when a selection last started, and so not selected from.
  final _aside = <Selectable>{};

  // What arrives after a frame is taken in after the next one, which nothing else may ask for: a notice that appears
  // on a still screen could not be selected.
  @override
  void add(Selectable selectable) {
    super.add(selectable);
    SchedulerBinding.instance.ensureVisualUpdate();
  }

  @override
  void remove(Selectable selectable) {
    // Back among the others, so that what is kept of it goes with it.
    if (_aside.remove(selectable)) selectables.add(selectable);
    super.remove(selectable);
  }

  // Flutter's region lets go of a container that says it is empty, and would not be heard from again.
  @override
  SelectionGeometry getSelectionGeometry() {
    final now = super.getSelectionGeometry();
    return now.hasContent || _aside.isEmpty
        ? now
        : const SelectionGeometry(
            status: SelectionStatus.none,
            hasContent: true,
          );
  }

  // Looked at as a selection starts or its start moves: not at each step of a drag, nor at a frame.
  @override
  SelectionResult dispatchSelectionEvent(SelectionEvent event) {
    if (event.type != SelectionEventType.clear &&
        event.type != SelectionEventType.endEdgeUpdate) {
      _sift();
    }
    return super.dispatchSelectionEvent(event);
  }

  void _sift() {
    final all = [...selectables, ..._aside];
    final gone = all.where(unseen).toSet();
    if (setEquals(gone, _aside)) return;
    // The list is made again: what a selection starts and ends at is found in it anew.
    Selectable? held(int index) => index < 0 ? null : selectables[index];
    final start = held(currentSelectionStartIndex);
    final end = held(currentSelectionEndIndex);
    for (final each in gone.difference(_aside)) {
      dispatchSelectionEventToChild(each, const ClearSelectionEvent());
      clearInternalSelectionStateForSelectable(each);
    }
    selectables = [
      for (final each in all)
        if (!gone.contains(each)) each,
    ]..sort(compareOrder);
    _aside
      ..clear()
      ..addAll(gone);
    currentSelectionStartIndex = start == null
        ? -1
        : selectables.indexOf(start);
    currentSelectionEndIndex = end == null ? -1 : selectables.indexOf(end);
  }
}

/// An action that, where a field or another area asks it as theirs, only does what they do.
class _Passed<T extends Intent> extends ContextAction<T> {
  _Passed(this.wanted, this.own);

  final bool Function(T intent) wanted;
  final void Function(T intent) own;

  @override
  bool isEnabled(T intent, [BuildContext? context]) =>
      callingAction?.isEnabled(intent) ?? wanted(intent);

  @override
  bool consumesKey(T intent) => callingAction?.consumesKey(intent) ?? true;

  @override
  Object? invoke(T intent, [BuildContext? context]) {
    if (callingAction case final theirs?) return theirs.invoke(intent);
    own(intent);
    return null;
  }
}

/// The recognizers Flutter's region is known to make. With others nothing is selectable, and debug says so.
@visibleForTesting
Set<Type> regionRecognizers = {
  TapAndPanGestureRecognizer,
  TapAndHorizontalDragGestureRecognizer,
  LongPressGestureRecognizer,
  TapGestureRecognizer,
};

bool _saidUnknown = false;

/// Flutter's region, with gestures that leave alone what [_AreaState] says is not theirs. It reads the widgets the
/// region builds: where Flutter builds others, the child is drawn with no selection.
class _Region extends SelectableRegion {
  const _Region({
    super.key,
    required this.area,
    required FocusNode super.focusNode,
    required super.selectionControls,
    required super.magnifierConfiguration,
    required super.contextMenuBuilder,
    required super.child,
  });

  final _AreaState area;

  @override
  State<SelectableRegion> createState() => _RegionState();
}

class _RegionState extends SelectableRegionState {
  _AreaState get _area => (widget as _Region).area;

  // Flutter asserts that build is called by the framework alone; this adds to what it built.
  @override
  Widget build(BuildContext context) {
    if (super.build(context)
        case TapRegion(
          :final groupId,
          child: CompositedTransformTarget(
            :final link,
            child: RawGestureDetector(
              :final gestures,
              :final behavior,
              child: Actions(
                :final actions,
                child: Focus(:final focusNode?, child: var content),
              ),
            ),
          ),
        )
        when setEquals(gestures.keys.toSet(), regionRecognizers)) {
      // Flutter's element for the browser's menu is a platform view for each region, in the page's own document
      // alone.
      if (content is PlatformSelectableRegionContextMenu) {
        // Only the browser's widget says its child, and the analyzer reads the other.
        // ignore: avoid_dynamic_calls
        content = (content as dynamic).child as Widget;
      }
      final region = TapRegion(
        groupId: groupId,
        onTapOutside: (_) {
          // As Flutter's region in a browser, without taking the focus from what is inside it.
          if (!kIsWeb) return;
          _area._keys.hasPrimaryFocus ? _area._keys.unfocus() : _area._clear();
        },
        child: CompositedTransformTarget(
          link: link,
          child: RawGestureDetector(
            gestures: _gated(gestures),
            behavior: behavior,
            excludeFromSemantics: true,
            child: Actions(
              actions: actions,
              child: Focus.withExternalFocusNode(
                focusNode: focusNode,
                includeSemantics: false,
                child: content,
              ),
            ),
          ),
        ),
      );
      // Tells this region from one of the app's own, for what opens a menu around them.
      return MetaData(
        metaData: TextMark.part,
        behavior: HitTestBehavior.translucent,
        child: region,
      );
    }
    assert(() {
      if (!_saidUnknown) {
        _saidUnknown = true;
        debugPrint(
          'caney: this Flutter\'s SelectableRegion is not the one known, and '
          'no text is selectable.',
        );
      }
      return true;
    }());
    return _area.widget.child;
  }

  /// Flutter's recognizers as the area has them. A finger's drag selects nothing, so that one is left out.
  Map<Type, GestureRecognizerFactory> _gated(
    Map<Type, GestureRecognizerFactory> theirs,
  ) {
    final area = _area;
    return {
      _Pan: _own<TapAndPanGestureRecognizer, _Pan>(theirs, () => _Pan(area), (
        it,
      ) {
        final down = it.onTapDown, start = it.onDragStart, end = it.onDragEnd;
        // A press that is a row's own leaves the selection as it is, however long it lasts: the region hears of
        // it once it is a drag.
        TapDragDownDetails? kept;
        it.onTapDown = (details) {
          final press = it.press;
          final own = press != null && press.pressed && !press.moved;
          kept = own ? details : null;
          if (!own) down?.call(details);
        };
        it.onDragStart = (details) {
          if (kept case final first?) down?.call(first);
          kept = null;
          start?.call(details);
        };
        it.onDragEnd = (details) {
          end?.call(details);
          area._takeIfSelected(it.press);
        };
      }),
      _Held: _own<LongPressGestureRecognizer, _Held>(
        theirs,
        () => _Held(area),
        (it) {
          final start = it.onLongPressStart, end = it.onLongPressEnd;
          it.onLongPressStart = (details) {
            it.press?.held = true;
            start?.call(details);
          };
          it.onLongPressEnd = (details) {
            end?.call(details);
            area._takeIfSelected(it.press);
          };
        },
      ),
      _Right: _own<TapGestureRecognizer, _Right>(theirs, () => _Right(area), (
        it,
      ) {
        // The menu opens as the button comes up, when nobody else took the press.
        final down = it.onSecondaryTapDown;
        it.onSecondaryTapDown = null;
        it.onSecondaryTapUp = (up) {
          down?.call(
            TapDownDetails(
              globalPosition: up.globalPosition,
              localPosition: up.localPosition,
              kind: up.kind,
            ),
          );
          if (it.press case final press?) area._takeKeys(press);
        };
      }),
    };
  }

  /// [O] made by [create], with the handlers Flutter gives its [T] and what [more] makes of them.
  static GestureRecognizerFactory
  _own<T extends GestureRecognizer, O extends T>(
    Map<Type, GestureRecognizerFactory> theirs,
    O Function() create,
    void Function(O it) more,
  ) => GestureRecognizerFactoryWithHandlers<O>(create, (it) {
    (theirs[T]! as GestureRecognizerFactory<T>).initializer(it);
    more(it);
  });
}

/// A mouse's drag that starts on words.
class _Pan extends TapAndPanGestureRecognizer {
  _Pan(this.area)
    : super(debugOwner: area, supportedDevices: {PointerDeviceKind.mouse});

  final _AreaState area;
  _Press? press;
  bool _lost = false;

  @override
  bool isPointerAllowed(PointerEvent event) {
    final down = area._presses[event.pointer];
    return down != null &&
        down.words &&
        !down.blocked &&
        super.isPointerAllowed(event);
  }

  @override
  void addAllowedPointer(PointerDownEvent event) {
    press = area._presses[event.pointer];
    super.addAllowedPointer(event);
  }

  @override
  void handleEvent(PointerEvent event) {
    final press = this.press;
    if (press == null) return super.handleEvent(event);
    // On a row a drag is one only once it is no press any more.
    if (press.pressed && event is PointerMoveEvent) {
      if (!press.moved) return;
      if (!press.sent) {
        press.sent = true;
        return super.handleEvent(
          event.copyWith(delta: event.position - press.origin),
        );
      }
    }
    // A press that went nowhere is the app's where something of it wants it; alone, Flutter's region has it.
    if (event is PointerUpEvent && !press.moved) {
      _lost = false;
      resolve(GestureDisposition.rejected);
      if (_lost && !press.pressed) area._clear();
    }
    super.handleEvent(event);
  }

  @override
  void rejectGesture(int pointer) {
    _lost = true;
    super.rejectGesture(pointer);
  }

  // Flutter claims a second press before it has moved, which takes it from what is carried and from a scrollbar.
  @override
  void resolve(GestureDisposition disposition) {
    if (disposition == GestureDisposition.accepted && !(press?.moved ?? true)) {
      return;
    }
    super.resolve(disposition);
  }
}

/// A finger held on words that nothing else takes: later than a long press of the app's, which so wins.
class _Held extends LongPressGestureRecognizer {
  _Held(this.area)
    : super(
        debugOwner: area,
        duration: kLongPressTimeout + const Duration(milliseconds: 50),
        supportedDevices: const {
          PointerDeviceKind.touch,
          PointerDeviceKind.stylus,
          PointerDeviceKind.invertedStylus,
        },
      );

  final _AreaState area;
  _Press? press;

  @override
  bool isPointerAllowed(PointerDownEvent event) {
    final down = area._presses[event.pointer];
    return down != null &&
        down.words &&
        !down.pressed &&
        !down.blocked &&
        super.isPointerAllowed(event);
  }

  @override
  void addAllowedPointer(PointerDownEvent event) {
    press = area._presses[event.pointer];
    super.addAllowedPointer(event);
  }
}

/// The right button, over words or with something selected.
class _Right extends TapGestureRecognizer {
  _Right(this.area) : super(debugOwner: area);

  final _AreaState area;
  _Press? press;

  @override
  bool isPointerAllowed(PointerDownEvent event) {
    final down = area._presses[event.pointer];
    return down != null &&
        !down.blocked &&
        !down.menu &&
        (down.words || area._selected) &&
        // The browser's menu copies what is selected: the area would collapse it at this press.
        !(kIsWeb && BrowserContextMenu.enabled && area._selected) &&
        super.isPointerAllowed(event) &&
        !area._rightWanted();
  }

  @override
  void addAllowedPointer(PointerDownEvent event) {
    press = area._presses[event.pointer];
    super.addAllowedPointer(event);
  }
}

/// Whether [object], below [root], is not painted or belongs to what is not shown: offstage, of no opacity, a page
/// under another, a child of a stack that shows one, a menu out in the overlay.
bool _hidden(RenderObject object, RenderObject root) {
  for (var node = object; node != root;) {
    final parent = node.parent;
    if (parent == null) return true;
    // A row of a list that is out of sight is still a row of it.
    if (parent is! RenderSliverMultiBoxAdaptor && !parent.paintsChild(node)) {
      return true;
    }
    // A stack that shows one, and the overlay that holds the pages, say so to a screen reader alone. A plain
    // stack shows all it has, and is not asked: it may have thousands.
    if (node.parentData is StackParentData &&
        (parent is! RenderStack || parent is RenderIndexedStack)) {
      var shown = false;
      parent.visitChildrenForSemantics(
        (child) => shown = shown || child == node,
      );
      if (!shown) return true;
    }
    node = parent;
  }
  return false;
}

/// A selected piece: [box] of [of] is where it stands.
typedef _Piece = ({
  RenderObject of,
  Rect box,
  String text,
  TextDirection? direction,
});

/// [pieces] with a break between lines and a tab between what stands apart on one, each line read in the direction of
/// its text. Flutter joins them with nothing between, from left to right.
String _inLines(List<_Piece> pieces) {
  final lines = <List<_Piece>>[];
  for (final piece in pieces) {
    final line = lines.lastOrNull;
    if (line != null &&
        line.last.of == piece.of &&
        piece.of is RenderParagraph) {
      // One paragraph, split where something stands in it.
      line.last = (
        of: piece.of,
        box: piece.box,
        text: line.last.text + piece.text,
        direction: piece.direction,
      );
    } else if (line != null && _gap(line.last, piece) != null) {
      line.add(piece);
    } else {
      lines.add([piece]);
    }
  }
  return lines
      .map((line) {
        final read = line.first.direction == TextDirection.rtl
            ? line.reversed.toList()
            : line;
        final text = StringBuffer(read.first.text);
        for (var i = 1; i < read.length; i++) {
          final before = read[i - 1].text;
          final gap = _gap(read[i - 1], read[i])!;
          final spaced = before.endsWith(' ') || before.endsWith('\n');
          text
            ..write(gap == ' ' && spaced ? '' : gap)
            ..write(read[i].text);
        }
        return text.toString();
      })
      .join('\n');
}

/// What stands between [a] and [b] on one line, or null where they are on two.
String? _gap(_Piece a, _Piece b) {
  final above = <RenderObject>{};
  for (RenderObject? up = a.of; up != null; up = up.parent) {
    above.add(up);
  }
  var common = b.of;
  while (!above.contains(common)) {
    common = common.parent!;
  }
  Rect place(_Piece piece) =>
      MatrixUtils.transformRect(piece.of.getTransformTo(common), piece.box);
  final first = place(a), second = place(b);
  // A row of a list that is out of sight stands nowhere, and is a line of its own.
  if (!first.isFinite || !second.isFinite) return null;
  final shared =
      (first.bottom < second.bottom ? first.bottom : second.bottom) -
      (first.top > second.top ? first.top : second.top);
  final lower = first.height < second.height ? first.height : second.height;
  if (shared <= lower / 2) return null;
  final apart = first.left < second.left
      ? second.left - first.right
      : first.left - second.right;
  return apart >= 8 ? '\t' : ' ';
}
