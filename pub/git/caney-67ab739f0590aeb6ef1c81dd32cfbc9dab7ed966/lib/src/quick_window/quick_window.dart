import 'dart:async';
import 'dart:ui' show ViewFocusEvent, ViewFocusState;

import 'package:flutter/foundation.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import '../presence/person_here.dart';
import '../windows/app_life.dart';
import '../windows/app_windows.dart';
import '../windows/frames.dart';
import '../windows/seam.dart' show QuickView, quickViewIn;
import 'quick_show.dart';
import 'quick_show_web.dart' if (dart.library.io) 'quick_show_io.dart';

/// Stands in for the system in caney's own tests.
QuickShow? quickShowForTesting;

/// What came of opening a [QuickWindow].
enum QuickOpening {
  /// It is there and has the keyboard.
  open,

  /// It is there, and the system kept the keyboard where it was: the person has to click it.
  behind,

  /// The person's session is locked: nothing was opened.
  locked,

  /// There are no such windows: a page, a phone, an app built without Flutter's windows.
  notHere,
}

/// A small window over the others for a moment, with the keyboard: to look something up, or to write a line down, and go on.
///
/// It goes on Escape, as it loses the keyboard and as the session is locked. One is open at a time in an app. It is not one of
/// [AppWindows.windows], it is no way back to an app without another window, and nothing keeps its place or size.
final class QuickWindow {
  QuickWindow({
    required this.windows,
    required this.title,
    required this._size,
    required this.builder,
    this.keeps = false,
  });

  /// The app's own ([AppWindows.of]).
  final AppWindows windows;

  /// Said by screen readers; drawn nowhere.
  final String title;

  /// What it shows, below no widget of the app's own, as with every other window.
  final WidgetBuilder builder;

  /// Whether it comes back as it was. If not it is built anew each time, and nothing of what was typed stays. On Windows only beside a main
  /// window made in Dart (`WindowsHost.run(mainWindow:)`): beside a stock runner's the window itself goes each time.
  final bool keeps;

  // One at a time, and one call after another: a key may be pressed again before the window is there.
  static QuickWindow? _current;
  static Future<void>? _work;

  static final QuickShow _system = createQuickShow(() => _current?._lost());
  static QuickShow get _show => quickShowForTesting ?? _system;

  // What the contents are built for; 0: nothing.
  final _contents = ValueNotifier(0);
  int _times = 0;
  final _open = ValueNotifier(false);
  Size _size;
  QuickView? _view;
  StreamSubscription<PersonEvent>? _person;

  // Whether it had the keyboard since it was opened: only then can it lose it.
  bool _had = false;
  bool _closing = false;
  bool _disposed = false;
  late final _escape = _UnusedEscape(() => unawaited(close()));

  /// Whether it is on the screen.
  ValueListenable<bool> get isOpen => _open;

  /// Opens it on the screen the person is at, or brings it to the front where it is open. Another that is open closes.
  Future<QuickOpening> open() => _next(_opened);

  /// Closes it, and gives the keyboard back to the program that had it.
  Future<void> close() => _next(() => _closed(giveBack: true));

  /// For a key that works in every program: opens it, and closes it where it is open with the keyboard.
  Future<void> toggle() => _next(() async {
    if (_open.value && (_view?.isActive ?? false)) {
      await _closed(giveBack: true);
    } else {
      await _opened();
    }
  });

  static Future<T> _next<T>(Future<T> Function() work) {
    final before = _work;
    final over = Completer<void>();
    final mine = _work = over.future;
    // The turn is taken before any work runs: a listener that it tells at once comes after it.
    final next = before == null ? work() : before.then((_) => work());
    void ended() {
      if (_work == mine) _work = null;
      over.complete();
    }

    next.then((_) => ended(), onError: (Object _, StackTrace _) => ended());
    return next;
  }

  Future<QuickOpening> _opened() async {
    if (_disposed || appLife.isEnding) return QuickOpening.notHere;
    if (_show.locked) return QuickOpening.locked;
    if (_current != this) await _current?._closed(giveBack: true);
    // Making or showing its window draws a frame, which cannot be inside another.
    if (inFrame) {
      final over = Completer<void>();
      afterFrame(over.complete);
      await over.future;
    }
    final token = appLife.takeToken();
    final view = _view ??= _make();
    if (view == null) return QuickOpening.notHere;
    _current = this;
    if (!_open.value) {
      if (!keeps || _contents.value == 0) _contents.value = ++_times;
      _open.value = true;
      // Drawn before it is seen: it would show what it held last.
      await _drawn();
      _person = personHere.events.listen((event) {
        if (event == PersonEvent.locked || event == PersonEvent.sleeping) {
          unawaited(close());
        }
      });
    }
    final had = await _show.open(view, _size, token);
    _had = _had || had;
    if (had) SchedulerBinding.instance.ensureVisualUpdate();
    return had ? QuickOpening.open : QuickOpening.behind;
  }

  QuickView? _make() {
    late final QuickView? view;
    view = quickViewIn(
      windows,
      title: title,
      size: _size,
      builder: _build,
      onChanged: _changed,
      onCloseRequested: () => unawaited(close()),
      onGone: () {
        if (_view != view) return;
        _view = null;
        unawaited(_next(() => _closed(giveBack: false)));
      },
    );
    if (view != null) _show.prepare(view);
    return view;
  }

  void _changed() {
    final had = _had;
    _judge();
    // Between two windows of one app Windows tells the one that loses the keyboard while it still has it, and nothing after that.
    if (had && _had) Timer.run(_judge);
  }

  // The system says so itself, also of one that opened without the keyboard and was clicked since.
  void _lost() {
    if (_open.value && !_closing) {
      unawaited(_next(() => _closed(giveBack: false)));
    }
  }

  void _judge() {
    if (!_open.value || _closing) return;
    final active = _view?.isActive ?? false;
    if (_had && !active) {
      _had = false;
      unawaited(_next(() => _closed(giveBack: false)));
    } else if (active) {
      _had = true;
    }
  }

  Future<void> _closed({required bool giveBack}) async {
    if (!_open.value || _closing) return;
    _closing = true;
    _had = false;
    if (_current == this) _current = null;
    final view = _view;
    final Future<void>? closed;
    try {
      // Hand the keyboard back and hide before isOpen listeners run.
      closed = view == null ? null : _show.close(view, giveBack: giveBack);
    } finally {
      _closing = false;
      _open.value = false;
    }
    unawaited(_person?.cancel());
    _person = null;
    if (closed != null) await closed;
    // It would keep the runner's window from ever being the last, whose `CloseGuard` is asked.
    if (_show.hiddenCounts && windows.main == null) {
      _view = null;
      view?.dispose();
    }
    if (!keeps) {
      _contents.value = 0;
      await _drawn();
    }
  }

  // An app with no window on the screen draws nothing by itself. Where the system does not draw in a hidden window it is not waited for.
  static Future<void> _drawn() {
    final done = Completer<void>();
    final patience = Timer(const Duration(milliseconds: 200), () {
      if (!done.isCompleted) done.complete();
    });
    SchedulerBinding.instance
      ..addPostFrameCallback((_) {
        patience.cancel();
        if (!done.isCompleted) done.complete();
      })
      ..scheduleForcedFrame();
    return done.future;
  }

  Widget _build(BuildContext context) => CallbackShortcuts(
    bindings: {const SingleActivator(LogicalKeyboardKey.escape): close},
    child: ListenableBuilder(
      listenable: Listenable.merge([_contents, _open]),
      builder: (context, _) => switch (_contents.value) {
        0 => const SizedBox.expand(),
        final times => TickerMode(
          key: ValueKey(times),
          enabled: _open.value,
          child: Actions(
            dispatcher: _escape,
            actions: {
              // A field asks this where no page is between, and throws where nobody answers.
              DismissIntent: CallbackAction<DismissIntent>(
                onInvoke: (_) {
                  unawaited(close());
                  return null;
                },
              ),
            },
            // Escape is heard with nothing in it that takes the keyboard.
            child: _QuickFocus(
              open: _open.value,
              hasKeyboard: () => _view?.isActive ?? false,
              child: Builder(builder: builder),
            ),
          ),
        ),
      },
    ),
  );

  /// Gives it another size in logical pixels, open or not: its top edge and its middle stay where they are. Asked in a frame,
  /// it is done right after that frame.
  void setSize(Size size) {
    if (size == _size) return;
    _size = size;
    _resize();
  }

  // Another size draws a frame before the call returns, so from inside one it waits for its end.
  void _resize() {
    final view = _view;
    if (view == null || !_open.value) return;
    if (inFrame) return afterFrame(_resize);
    _show.resize(view, _size);
  }

  /// Closes it for good.
  Future<void> dispose() => _next(() async {
    if (_disposed) return;
    _disposed = true;
    await _closed(giveBack: true);
    final view = _view;
    _view = null;
    view?.dispose();
  });

  /// The next test begins with none.
  @visibleForTesting
  static void forgetForTesting() {
    _current = null;
    _work = null;
  }
}

/// Gives the contents' autofocus another chance after the window can lay out and take keys.
final class _QuickFocus extends StatefulWidget {
  const _QuickFocus({
    required this.open,
    required this.hasKeyboard,
    required this.child,
  });

  final bool open;
  final bool Function() hasKeyboard;
  final Widget child;

  @override
  State<_QuickFocus> createState() => _QuickFocusState();
}

final class _QuickFocusState extends State<_QuickFocus>
    with WidgetsBindingObserver {
  final _scope = FocusScopeNode(debugLabel: 'Quick window');
  final _manager = FocusManager.instance;
  FocusNode? _last;
  bool _waiting = false, _settled = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _manager.addListener(_remember);
    _afterFrame();
  }

  @override
  void didUpdateWidget(_QuickFocus oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.open && !oldWidget.open) {
      _settled = false;
      _afterFrame();
    }
  }

  @override
  void didChangeViewFocus(ViewFocusEvent event) {
    if (widget.open &&
        !_settled &&
        event.state == ViewFocusState.focused &&
        event.viewId == View.maybeOf(context)?.viewId) {
      _afterFrame();
      SchedulerBinding.instance.ensureVisualUpdate();
    }
  }

  void _remember() {
    final focus = _manager.primaryFocus;
    if (widget.open &&
        focus != null &&
        focus is! FocusScopeNode &&
        focus.ancestors.contains(_scope)) {
      _last = focus;
    }
  }

  void _afterFrame() {
    if (_waiting || !widget.open || _settled) return;
    _waiting = true;
    // Use natural frames until there is a focus choice, including when a page is built later.
    SchedulerBinding.instance.addPostFrameCallback(
      (_) => scheduleMicrotask(_settle),
    );
  }

  void _settle() {
    _waiting = false;
    if (!mounted || !widget.open || _settled) return;
    if (widget.hasKeyboard()) {
      _manager.applyFocusChangesIfNeeded();
      final focus = _manager.primaryFocus;
      if (focus == _scope || (focus?.ancestors.contains(_scope) ?? false)) {
        if (focus is FocusScopeNode) {
          // A view focus event may select just the route scope. EditableText's
          // own one-shot autofocus can run before its first layout.
          final target = _target(focus);
          if (target != null) {
            _settled = true;
            target.requestFocus();
          }
        } else {
          _settled = true;
        }
      }
    }
    _afterFrame();
  }

  FocusNode? _target(FocusScopeNode scope) {
    final last = _last;
    FocusNode? autofocus;
    for (final node in scope.traversalDescendants) {
      if (node.ancestors
          .takeWhile((ancestor) => ancestor != scope)
          .any(
            (ancestor) => ancestor is FocusScopeNode && ancestor.skipTraversal,
          )) {
        continue;
      }
      if (node == last) return node;
      if (autofocus != null) continue;
      final field = node.context?.findAncestorStateOfType<EditableTextState>();
      if (field != null &&
          field.widget.focusNode == node &&
          field.widget.autofocus &&
          field.renderEditable.hasSize) {
        autofocus = node;
      }
    }
    return autofocus;
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _manager.removeListener(_remember);
    _scope.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => FocusScope.withExternalFocusNode(
    focusScopeNode: _scope,
    autofocus: true,
    child: widget.child,
  );
}

/// Hears of an Escape that a text field took and nothing came of. Below a `WidgetsApp` a field answers every `DismissIntent`, so the key counts as
/// used; with no toolbar to hide it asks what is around it, which comes by here as well: suggestions, a menu, a dialog.
final class _UnusedEscape extends ActionDispatcher {
  _UnusedEscape(this.unused);

  final VoidCallback unused;
  EditableTextState? _asking;
  bool _used = false;

  T _watch<T>(
    Action<Intent> action,
    Intent intent,
    BuildContext? context,
    T Function() invoke,
  ) {
    if (intent is! DismissIntent) return invoke();
    if (_asking case final field?) {
      _used |= _closes(action, field);
      return invoke();
    }
    final field = (context ?? primaryFocus?.context)
        ?.findAncestorStateOfType<EditableTextState>();
    if (field == null ||
        // An input method's, where the key comes here before it.
        field.textEditingValue.isComposingRangeValid ||
        // ignore: invalid_use_of_visible_for_testing_member, nothing else says whether the toolbar is there.
        (field.selectionOverlay?.toolbarIsVisible ?? false)) {
      return invoke();
    }
    _asking = field;
    _used = false;
    try {
      return invoke();
    } finally {
      _asking = null;
      if (!_used) unused();
    }
  }

  // The suggestions of a field and a field's menu answer while they are closed too.
  bool _closes(Action<Intent> action, EditableTextState field) =>
      switch (action) {
        DismissMenuAction(:final controller) => controller.isOpen,
        DismissAction() => true,
        _ =>
          field.context
                  .findAncestorWidgetOfExactType<OverlayPortal>()
                  ?.controller
                  .isShowing ??
              true,
      };

  @override
  Object? invokeAction(
    covariant Action<Intent> action,
    covariant Intent intent, [
    BuildContext? context,
  ]) => _watch(
    action,
    intent,
    context,
    () => super.invokeAction(action, intent, context),
  );

  @override
  (bool, Object?) invokeActionIfEnabled(
    covariant Action<Intent> action,
    covariant Intent intent, [
    BuildContext? context,
  ]) => _watch(
    action,
    intent,
    context,
    () => super.invokeActionIfEnabled(action, intent, context),
  );
}
