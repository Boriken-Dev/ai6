import 'dart:async';
import 'dart:ui' show AppExitResponse;

import 'package:flutter/widgets.dart';

import 'app_life.dart';
import 'close_guard_io.dart'
    if (dart.library.js_interop) 'close_guard_web.dart'
    as platform;
import 'seam.dart' show activateWindowOf;

/// Asks before the window it is in closes, while there is something to lose: a file not saved, a session that is open.
///
/// It guards the window it is drawn in, so a panel that goes out to a window takes its guard along. A window the app closes itself
/// (`AppWindowHandle.close`) is not asked about.
class CloseGuard extends StatefulWidget {
  const CloseGuard({
    super.key,
    required this.holds,
    required this.ask,
    required this.child,
  });

  /// Whether there is something to lose now. Asked at the moment of closing, and answered at once: a browser waits for nothing.
  final bool Function() holds;

  /// Asks the person, in the window of the context it is given; true lets the window close. In a browser it is not called: a page
  /// may only have the browser ask, in the browser's words.
  final Future<bool> Function(BuildContext context) ask;

  final Widget child;

  @override
  State<CloseGuard> createState() => _CloseGuardState();
}

class _CloseGuardState extends State<CloseGuard> {
  int? _view;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final view = View.of(context).viewId;
    if (view == _view) return;
    _leave();
    closeGuards._add(view, this);
    _view = view;
  }

  @override
  void dispose() {
    _leave();
    super.dispose();
  }

  void _leave() {
    if (_view case final view?) closeGuards._remove(view, this);
  }

  bool get _holds {
    try {
      return widget.holds();
    } catch (error, stack) {
      _report(error, stack);
      return false;
    }
  }

  // An error lets the window close: one that cannot be closed at all is worse.
  Future<bool> _ask() async {
    if (activateWindowOf(context) case final hidden?) await hidden;
    if (!mounted || appLife.isEnding) return true;
    try {
      return await widget.ask(context);
    } catch (error, stack) {
      _report(error, stack);
      return true;
    }
  }

  void _report(Object error, StackTrace stack) => FlutterError.reportError(
    FlutterErrorDetails(
      exception: error,
      stack: stack,
      library: 'caney',
      context: ErrorDescription('while asking whether a window may close'),
    ),
  );

  @override
  Widget build(BuildContext context) => widget.child;
}

/// The guards of the app's windows.
final closeGuards = CloseGuards._();

final class CloseGuards with WidgetsBindingObserver {
  CloseGuards._();

  final _views = <int, List<_CloseGuardState>>{};
  final _asking = <int?, Future<bool>>{};

  void _add(int view, _CloseGuardState guard) {
    if (_views.isEmpty) WidgetsBinding.instance.addObserver(this);
    final guards = _views.putIfAbsent(view, () => []);
    if (guards.isEmpty) platform.watchUnload(view, holds);
    guards.add(guard);
  }

  void _remove(int view, _CloseGuardState guard) {
    final guards = _views[view];
    if (guards == null || !guards.remove(guard) || guards.isNotEmpty) return;
    _views.remove(view);
    platform.unwatchUnload(view);
    if (_views.isEmpty) WidgetsBinding.instance.removeObserver(this);
  }

  /// Whether a question about closing [view]'s window, or every window, is open.
  bool isAsking(int view) =>
      _asking.containsKey(view) || _asking.containsKey(null);

  /// Whether a guard of [view], or of any window for null, has something to lose.
  bool holds(int? view) => _of(view).any((guard) => guard._holds);

  List<_CloseGuardState> _of(int? view) => view == null
      ? [for (final guards in _views.values) ...guards]
      : [...?_views[view]];

  /// Asks the guards of [view], or of every window for null, one after another, until one refuses. A window asked to close again
  /// meanwhile waits for the same answer; the whole app does not close while a window's question is open. Once the app ends nobody is asked any
  /// more, and no window closes before it.
  Future<bool> mayClose(int? view) {
    if (appLife.isEnding) return Future.value(false);
    final going = _asking[view] ?? _asking[null];
    if (going != null) return going;
    if (view == null && _asking.isNotEmpty) return Future.value(false);
    final guards = _of(view);
    return _asking[view] = _ask(guards).whenComplete(() {
      _asking.remove(view);
    });
  }

  Future<bool> _ask(List<_CloseGuardState> guards) async {
    for (final guard in guards) {
      if (!guard.mounted || !guard._holds) continue;
      if (!await guard._ask() || appLife.isEnding) return false;
    }
    return true;
  }

  /// The app closes [view]'s window itself: nothing is asked.
  void release(int view) => platform.unwatchUnload(view);

  @override
  Future<AppExitResponse> didRequestAppExit() async =>
      // Asked before, where the app quits by caney.
      appLife.isOwnRound || await mayClose(null)
      ? AppExitResponse.exit
      : AppExitResponse.cancel;

  @visibleForTesting
  bool get isEmpty => _views.isEmpty;
}
