import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import '../../windows.dart' show WindowFullscreen;
import 'edges.dart' show fieldOf;
import 'kept_alive.dart';
import 'key_claims.dart';
import 'open_menus.dart' show inFront;

/// Escape leaves the page [child] is, as Back does: for a whole page over another, which is no dialog and so has
/// nothing for the key.
///
/// ```dart
/// MaterialPageRoute<void>(builder: (context) => Scaffold(body: EscapeLeaves(child: ...)))
/// ```
///
/// It asks first that the page is shown (no `KeptAlive`, `IndexedStack`, `Visibility` or `Offstage` above hides it) and
/// that the focus is on its route, in it or beside it, or in nothing: not in another pane's navigator, nor under a
/// dialog or a page that a navigator within it has over that.
///
/// It is then the last to have Escape. What is in [child] and has a use for it goes first: a key binding of the app's, a
/// field being composed in, an open menu, dropdown, drawer or list of offered words, the menu of a selection.
/// Otherwise the route is asked to pop (`Navigator.maybePop`, so a `PopScope` is heard), also where nothing in the
/// page has the focus. Where there is nothing to pop, and in a browser's full screen, nothing is taken. One press
/// leaves one page: its repeats and its release reach nobody.
class EscapeLeaves extends StatefulWidget {
  const EscapeLeaves({super.key, required this.child});

  final Widget child;

  @override
  State<EscapeLeaves> createState() => _EscapeLeavesState();
}

class _EscapeLeavesState extends State<EscapeLeaves> {
  static final _here = <_EscapeLeavesState>{};
  static FocusManager? _listening;
  static PhysicalKeyboardKey? _held;

  ModalRoute<Object?>? _route;

  @override
  void initState() {
    super.initState();
    _here.add(this);
    final manager = FocusManager.instance;
    if (identical(manager, _listening)) return;
    _listening = manager
      ..addEarlyKeyEventHandler(_swallowed)
      ..addLateKeyEventHandler(_elsewhere);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _route = ModalRoute.of(context);
  }

  @override
  void dispose() {
    _here.remove(this);
    if (_here.isEmpty) {
      _listening
        ?..removeEarlyKeyEventHandler(_swallowed)
        ..removeLateKeyEventHandler(_elsewhere);
      _listening = null;
    }
    super.dispose();
  }

  static bool _isEscape(KeyEvent event) {
    final keys = HardwareKeyboard.instance;
    return event is KeyDownEvent &&
        event.logicalKey == LogicalKeyboardKey.escape &&
        !keys.isShiftPressed &&
        !keys.isControlPressed &&
        !keys.isAltPressed &&
        !keys.isMetaPressed;
  }

  // Whether there is something to go back to, or a question before going, in a page that is shown.
  bool get _leaves {
    final route = _route;
    return route != null &&
        inFront(route) &&
        _shown &&
        route.popDisposition != RoutePopDisposition.bubble &&
        !(kIsWeb && (WindowFullscreen.of(context)?.value ?? false));
  }

  // A `KeptAlive` and an `IndexedStack` say so to those below; an `Offstage` says nothing of itself.
  bool get _shown {
    if (!Visibility.of(context) || !KeptAlive.shownOf(context)) return false;
    var offstage = false;
    context.visitAncestorElements((element) {
      if (element.widget case Offstage(offstage: true)) offstage = true;
      return !offstage;
    });
    return !offstage;
  }

  // The route of [at], and then of each navigator around it.
  static Iterable<ModalRoute<Object?>> _routes(BuildContext at) sync* {
    for (var route = ModalRoute.of(at); route != null;) {
      yield route;
      final navigator = route.navigator;
      route = navigator == null ? null : ModalRoute.of(navigator.context);
    }
  }

  // Whether what has to go first lies between [focus] and this page's route: a dialog, or a page of a navigator
  // within that has no `EscapeLeaves` of its own.
  bool _covered(FocusNode? focus) {
    final at = focus?.context;
    if (at == null || !at.mounted) return false;
    final routes = _routes(at).toList();
    final here = routes.indexOf(_route!);
    return here > 0 &&
        routes
            .take(here)
            .any((route) => route.popDisposition != RoutePopDisposition.bubble);
  }

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (!_isEscape(event) ||
        !_leaves ||
        _covered(FocusManager.instance.primaryFocus) ||
        _used(FocusManager.instance.primaryFocus, context)) {
      return KeyEventResult.ignored;
    }
    _leave(event.physicalKey);
    return KeyEventResult.handled;
  }

  // A menu of Flutter's has `Shortcuts` of its own for Escape, which keep the key from a field whether or not
  // anything answers them. Nothing above would hear of it: where they are the first to be asked and nothing answers,
  // the page is left before.
  static KeyEventResult _swallowed(KeyEvent event) {
    if (!_isEscape(event)) return KeyEventResult.ignored;
    final focus = FocusManager.instance.primaryFocus;
    final at = _dismisser(focus, event);
    if (at == null) return KeyEventResult.ignored;
    _EscapeLeavesState? page;
    at.visitAncestorElements((element) {
      if (element case StatefulElement(:final _EscapeLeavesState state)
          when state._leaves) {
        page = state;
      }
      return page == null;
    });
    if (page == null || page!._covered(focus) || _used(focus, page!.context)) {
      return KeyEventResult.ignored;
    }
    // A tooltip that is open closes first; its own handler may have been asked already.
    if (RawTooltip.dismissAllToolTips()) return KeyEventResult.handled;
    page!._leave(event.physicalKey);
    return KeyEventResult.handled;
  }

  // Where the `Shortcuts` listens that is the first to take [event] from [focus] up, and takes it for a dismissal.
  // Null where something else is asked before, which may have a use of its own.
  static BuildContext? _dismisser(FocusNode? focus, KeyEvent event) {
    for (var node = focus; node != null; node = node.parent) {
      if (node.onKeyEvent == null) continue;
      final at = node.context;
      if (at == null || !at.mounted) return null;
      Widget? around;
      at.visitAncestorElements((element) {
        around = element.widget;
        return false;
      });
      if (around case Shortcuts(:final shortcuts)) {
        for (final entry in shortcuts.entries) {
          if (entry.key.accepts(event, HardwareKeyboard.instance)) {
            return entry.value is DismissIntent ? at : null;
          }
        }
      } else {
        return null;
      }
    }
    return null;
  }

  // Nothing took the key, and the focus is in no page that could: of those in front, the innermost is left.
  static KeyEventResult _elsewhere(KeyEvent event) {
    if (!_isEscape(event)) return KeyEventResult.ignored;
    final focus = FocusManager.instance.primaryFocus;
    _EscapeLeavesState? page;
    var depth = -1;
    for (final each in _here) {
      final at = (each.context as Element).depth;
      if (at > depth &&
          each._leaves &&
          each._isBeside(focus?.context) &&
          !each._covered(focus)) {
        page = each;
        depth = at;
      }
    }
    if (page == null || _used(focus, null)) return KeyEventResult.ignored;
    page._leave(event.physicalKey);
    return KeyEventResult.handled;
  }

  // Whether [focus] is on this page's route or one within it, and not in the page, whose own node has then been
  // asked; or nothing in particular has the focus.
  bool _isBeside(BuildContext? focus) {
    if (focus == null || !focus.mounted) return true;
    final view = View.maybeOf(focus);
    if (view != null && view.viewId != View.of(context).viewId) return false;
    if (!_routes(focus).contains(_route) && !_isScopeAround(focus)) {
      return false;
    }
    var within = false;
    focus.visitAncestorElements((element) {
      within = identical(element, context);
      return !within;
    });
    return !within;
  }

  // Whether the focus is a scope's own, around this page: nothing on the way to it has it.
  bool _isScopeAround(BuildContext focus) {
    if (FocusManager.instance.primaryFocus is! FocusScopeNode) return false;
    var around = false;
    context.visitAncestorElements((element) {
      around = identical(element, focus);
      return !around;
    });
    return around;
  }

  // Whether Escape has a use where the focus is, below [until].
  static bool _used(FocusNode? focus, BuildContext? until) {
    final at = focus?.context;
    if (at == null || !at.mounted) return false;
    final composing = fieldOf(focus)?.textEditingValue.composing;
    if (composing != null && composing.isValid && !composing.isCollapsed) {
      return true;
    }
    var actions = 0;
    var offering = false, open = false;
    at.visitAncestorElements((element) {
      if (identical(element, until)) return false;
      switch (element.widget) {
        case Actions(actions: final here):
          if (here[DismissIntent] case final action?
              when _enabled(action, at)) {
            actions++;
          }
        case OverlayPortal(:final controller):
          offering = offering || controller.isShowing;
        // A field, a selection and offered words each have an action that is always there and passes the key on
        // where they have no use for it: it does not count, what they show does.
        case RawAutocomplete():
          actions--;
          open = open || offering;
        default:
      }
      if (element is StatefulElement) {
        switch (element.state) {
          case final EditableTextState field:
            actions--;
            // ignore: invalid_use_of_visible_for_testing_member
            open = open || (field.selectionOverlay?.toolbarIsVisible ?? false);
          case final SelectableRegionState text:
            actions--;
            // ignore: invalid_use_of_visible_for_testing_member
            open = open || (text.selectionOverlay?.toolbarIsVisible ?? false);
        }
      }
      return !open;
    });
    return open || actions > 0;
  }

  static bool _enabled(Action<Intent> action, BuildContext at) {
    const intent = DismissIntent();
    // A menu's says it is enabled while the menu is shut too, and a `DropdownMenu` keeps it there.
    if (action case DismissMenuAction(:final controller)) {
      return controller.isOpen;
    }
    return action is ContextAction<Intent>
        ? action.isEnabled(intent, at)
        : action.isEnabled(intent);
  }

  void _leave(PhysicalKeyboardKey key) {
    // What comes into view, a question or the page under, hears nothing more of this press.
    _held = key;
    forgetAsAppReturns(_forgetHeld);
    FocusManager.instance
      ..removeEarlyKeyEventHandler(_rest)
      ..addEarlyKeyEventHandler(_rest);
    _route!.navigator!.maybePop();
  }

  static void _forgetHeld() => _held = null;

  static KeyEventResult _rest(KeyEvent event) {
    if (event.physicalKey != _held) return KeyEventResult.ignored;
    if (event is! KeyRepeatEvent) {
      FocusManager.instance.removeEarlyKeyEventHandler(_rest);
      _held = null;
    }
    // A new press is one whose release was lost with the window's focus.
    return event is KeyDownEvent
        ? KeyEventResult.ignored
        : KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) => Focus(
    canRequestFocus: false,
    skipTraversal: true,
    includeSemantics: false,
    onKeyEvent: _key,
    child: widget.child,
  );
}
