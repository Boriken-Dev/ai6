import 'dart:async';

import 'package:flutter/foundation.dart';

import '../shell/anywhere_key.dart';
import '../shell/chord_id.dart';
import '../shell/shortcuts.dart';
import '../windows/app_life.dart';
import 'anywhere_system.dart';
import 'platform_stub.dart' if (dart.library.io) 'platform_io.dart' as platform;

/// Stands in for the system in a test.
AnywhereSystem? anywhereSystemForTesting;

/// The app's shortcuts that work in every program.
///
/// Keys that others need are not asked for, and are `unusable`: with neither Ctrl, Alt nor Cmd (F13 to F24 need none); a letter, a digit or an
/// editing key with only one of these and no Shift; Tab, Escape, Alt+F4 and Ctrl+Alt+Delete. On Windows also the Windows key, F12, and what
/// types a character with AltGr on a keyboard of the person's. On macOS also Option with these keys, with Shift or without: it types.
abstract final class AnywhereKeys {
  static final _keeper = _Keeper();

  /// Has the system call [actions] (by id) for the shortcuts of [table] made with [ShortcutSpec.anywhere], and for no others; completes as
  /// [states] says how each stands. Call it again with every new table: what did not change is left as it is, and the newest call counts.
  ///
  /// An action is run once a press. A window it raises comes to the front, as after a click.
  static Future<void> follow(
    ShortcutTable table,
    Map<String, VoidCallback> actions,
  ) => _keeper.follow(table, actions);

  /// How each shortcut stands, by its id; one with no keys or no action is not in it.
  static ValueListenable<Map<String, AnywhereKey>> get states => anywhereStates;

  /// Lets all of them go. As the app ends that is done by itself.
  static Future<void> clear() => _keeper.clear();

  /// For `TestAnywhereKeys`: the next test begins with none.
  @visibleForTesting
  static void forgetForTesting() => _keeper.forget();
}

final class _Keeper implements AnywhereHost {
  // Keys that another program had may be free by now.
  static const _again = Duration(seconds: 30);

  AnywhereSystem? _system;
  Map<String, VoidCallback> _actions = const {};
  List<AnywhereWish> _wishes = const [];
  Map<String, String> _chords = const {};
  Future<void>? _work;
  Timer? _retry;
  int _turn = 0;

  Future<void> follow(ShortcutTable table, Map<String, VoidCallback> actions) {
    _actions = Map.of(actions);
    final wishes = <AnywhereWish>[
      for (final spec in table.specs)
        if (spec.anywhere && actions.containsKey(spec.id))
          if (table.activator(spec.id) case final keys?)
            (id: spec.id, what: spec.what, keys: keys),
    ];
    if (_isSame(wishes, _wishes)) return _work ?? Future.value();
    _wishes = wishes;
    _chords = {
      for (final wish in wishes)
        wish.id:
            table.overrides[wish.id] ??
            table.specs.firstWhere((spec) => spec.id == wish.id).keys!,
    };
    return _ask();
  }

  static bool _isSame(List<AnywhereWish> a, List<AnywhereWish> b) =>
      a.length == b.length &&
      [
        for (final (at, wish) in a.indexed)
          wish.id == b[at].id &&
              wish.what == b[at].what &&
              chordId(wish.keys) == chordId(b[at].keys),
      ].every((same) => same);

  // One after another.
  Future<void> _next(Future<void> Function() work) {
    late final Future<void> all;
    all = (_work?.then((_) => work()) ?? work()).whenComplete(() {
      if (_work == all) _work = null;
    });
    return _work = all;
  }

  // Of several that wait the last alone.
  Future<void> _ask() {
    final turn = ++_turn;
    _retry?.cancel();
    return _next(() async {
      if (turn != _turn) return;
      final wishes = _wishes;
      final may = [
        for (final wish in wishes)
          if (canBeAnywhere(wish.keys)) wish,
      ];
      var answers = const <String, AnywhereKey>{};
      if (may.isNotEmpty || _system != null) {
        final system = _system ??=
            anywhereSystemForTesting ?? platform.createAnywhereSystem();
        appLife.leaving.add(clear);
        try {
          answers = await system?.set(may, this) ?? const {};
        } on Object catch (error, stack) {
          _report(error, stack, 'while asking for keys that work everywhere');
        }
      }
      if (turn != _turn) return;
      _tell({
        for (final wish in wishes)
          wish.id:
              answers[wish.id] ??
              AnywhereKey(
                may.contains(wish)
                    ? AnywhereKeyState.notHere
                    : AnywhereKeyState.unusable,
              ),
      });
    });
  }

  void _tell(Map<String, AnywhereKey> states) {
    if (!mapEquals(states, anywhereStates.value)) {
      anywhereStates.value = Map.unmodifiable(states);
    }
    _retry?.cancel();
    _retry = states.values.any((key) => key.state == AnywhereKeyState.taken)
        ? Timer(_again, _ask)
        : null;
  }

  @override
  void changed(String id, AnywhereKey key) {
    if (!_wishes.any((wish) => wish.id == id)) return;
    _tell({...anywhereStates.value, id: key});
  }

  @override
  void pressed(String id, {String? token}) {
    if (anywhereRecorder case final recorder?) {
      if (_chords[id] case final keys?) return recorder(keys);
    }
    final action = _actions[id];
    // One let go meanwhile, or an app that does its last work.
    if (action == null || !_chords.containsKey(id) || appLife.isEnding) return;
    appLife.clicked(token);
    try {
      action();
    } catch (error, stack) {
      _report(error, stack, 'while answering keys that work everywhere');
    }
  }

  Future<void> clear() {
    _turn++;
    _retry?.cancel();
    _retry = null;
    _actions = const {};
    _wishes = const [];
    _chords = const {};
    appLife.leaving.remove(clear);
    if (anywhereStates.value.isNotEmpty) anywhereStates.value = const {};
    return _next(() async {
      final system = _system;
      _system = null;
      await system?.stop();
    });
  }

  void forget() {
    unawaited(clear());
    _system = null;
    _work = null;
  }
}

void _report(Object error, StackTrace stack, String doing) =>
    FlutterError.reportError(
      FlutterErrorDetails(
        exception: error,
        stack: stack,
        library: 'caney',
        context: ErrorDescription(doing),
      ),
    );
