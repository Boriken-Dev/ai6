import 'dart:async';
import 'dart:ui' show AppExitResponse, AppExitType;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart'
    show WidgetsBinding, WidgetsBindingObserver;

import 'app_end.dart';
import 'close_guard.dart' show closeGuards;
import 'main_end_io.dart' if (dart.library.js_interop) 'main_end_web.dart';
import 'main_keeper.dart';

/// Stands in for a phone in caney's own tests.
@visibleForTesting
bool? appsEndForTesting;

/// Stands in for the engine's exit in caney's own tests.
@visibleForTesting
Future<void> Function()? appExitForTesting;

/// How long a second Quit is taken for the first one pressed again, or a key held down, and not for a wish to end the app as it is.
const lastWorkPatience = Duration(seconds: 5);

/// What the parts of caney know of the app as one: its main window, its tray icon, and its end.
final appLife = AppLife._();

/// How near its end the app is.
enum LifeStage {
  on,

  /// Whoever may refuse is asked, each once.
  asking,

  /// Nothing keeps the app any more: its windows take no input, and nobody is asked.
  ending,
}

/// Every quitting that can wait goes one way: whoever may refuse is asked, the last work is done and then what caney itself still has to do, and
/// the app exits by its own call. The system's request to end is answered no at once for that: macOS ends an app that is asked a second time
/// before it has answered.
final class AppLife with WidgetsBindingObserver {
  AppLife._();

  /// The main window made in Dart, while there is one.
  MainKeeper? main;

  /// Whether the person can get the app back with no window of it on the screen; null while nothing has said. A window is hidden only then.
  final reachable = ValueNotifier<bool?>(null);

  /// Whether no window of the app is on the screen: the system's word for "in front" is not to be believed then, since it is kept for windows
  /// that are hidden as well.
  final unseen = ValueNotifier(false);

  final stage = ValueNotifier(LifeStage.on);

  bool get isEnding => stage.value == LifeStage.ending;

  /// Keeps where the windows are.
  final placesKept = <Future<void> Function()>{};

  /// Done last, once nothing else is left: the tray icon goes.
  final leaving = <Future<void> Function()>{};

  String? _token;
  final _tokenAge = Stopwatch();

  /// Keeps the activation token of a click outside the app's windows, for the window it is about to raise.
  void clicked(String? token) {
    _token = token;
    _tokenAge
      ..reset()
      ..start();
  }

  /// The token of a click just made, once.
  String? takeToken() {
    final token = _tokenAge.elapsed < const Duration(seconds: 5)
        ? _token
        : null;
    _token = null;
    return token;
  }

  /// What the app does last, once.
  Future<void> Function()? lastWork;

  // What the attempt under way comes to.
  late Completer<bool> _answer;

  // Ends the wait for a last work that has had its time.
  Completer<void>? _enough;

  // Done with all but the exit.
  late Completer<void> _ready;
  bool _worked = false;

  static final _round = Object();

  /// Whether the observers of Flutter are asked by [quit], which has asked the guards already and settles by itself. A round of the system's own may
  /// go on at the same time, so [stage] does not tell.
  bool get isOwnRound => Zone.current[_round] == true;

  /// Whether the app ends: false where somebody refused.
  Future<bool> quit() {
    if (!(appsEndForTesting ?? appsEnd)) return Future.value(false);
    switch (stage.value) {
      case LifeStage.on:
        hearSystem();
        _answer = Completer();
        stage.value = LifeStage.asking;
        unawaited(_ask());
      case LifeStage.asking:
        break;
      case LifeStage.ending:
        _enough?.complete();
        _enough = null;
    }
    return _answer.future;
  }

  Future<void> _ask() async {
    final may =
        await closeGuards.mayClose(null) &&
        // Those who listen to Flutter themselves (`AppLifecycleListener`) may refuse as well.
        await runZoned(
              // ignore: invalid_use_of_protected_member
              WidgetsBinding.instance.handleRequestAppExit,
              zoneValues: {_round: true},
            ) ==
            AppExitResponse.exit;
    // The session may have ended meanwhile.
    if (stage.value != LifeStage.asking) return;
    if (may) return _finish(atOnce: false);
    stage.value = LifeStage.on;
    _answer.complete(false);
  }

  /// The person signs out, or the computer goes off: nobody is asked any more, and nothing is waited for before the work begins.
  /// Completes once all is done but the exit, for one that can hold the system up until then.
  Future<void> sessionEnds() {
    switch (stage.value) {
      case LifeStage.on:
        _answer = Completer();
      case LifeStage.asking:
        break;
      case LifeStage.ending:
        unawaited(quit());
        return _ready.future;
    }
    appEnd.settleAtOnce();
    unawaited(_finish(atOnce: true));
    return _ready.future;
  }

  Future<void> _finish({required bool atOnce}) async {
    _ready = Completer();
    stage.value = LifeStage.ending;
    try {
      final work = _work();
      if (!atOnce) await work;
      await Future.wait([work, settle()]);
      _ready.complete();
      await leave();
      await exit();
      _answer.complete(true);
    } catch (error, stack) {
      // The app goes on after all, and what may have taken its icon away does not bring it back.
      if (reachable.value != null) reachable.value = false;
      stage.value = LifeStage.on;
      _answer.completeError(error, stack);
    }
  }

  /// Ends the app with nothing asked and nothing done.
  Future<void> exit() async {
    // For an app that runs without `WindowsHost`, which has it already.
    guardMainEnd();
    beforeExit();
    try {
      await (appExitForTesting?.call() ??
          ServicesBinding.instance.exitApplication(AppExitType.required));
    } on PlatformException {
      // Linux's engine keeps the first such call for good, a refused one too, and fails every other. It always takes `pop`.
      await SystemNavigator.pop();
    }
  }

  /// Has the system's requests to end come here first, and not to everybody who listens: each of those is asked once then, by [quit].
  void hearSystem() {
    WidgetsBinding.instance
      ..removeObserver(this)
      ..addObserver(this);
    SystemChannels.platform.setMethodCallHandler((call) async {
      // What Flutter's own handler knows besides is of phones.
      if (call.method != 'System.requestAppExit') {
        throw MissingPluginException(call.method);
      }
      return {'response': (await _requested()).name};
    });
  }

  Future<AppExitResponse> _requested() async {
    // The system's own end of an app that has no last work is let be.
    if (lastWork == null && stage.value == LifeStage.on) {
      // ignore: invalid_use_of_protected_member
      final answer = await WidgetsBinding.instance.handleRequestAppExit();
      if (answer == AppExitResponse.exit) beforeExit();
      return answer;
    }
    unawaited(quit());
    return AppExitResponse.cancel;
  }

  /// For a round that did not come by [hearSystem], since somebody else hears the system: the last work is not to be left out.
  @override
  Future<AppExitResponse> didRequestAppExit() async {
    if (isOwnRound || lastWork == null) return AppExitResponse.exit;
    unawaited(quit());
    return AppExitResponse.cancel;
  }

  Future<void> _work() async {
    final work = lastWork;
    if (work == null || _worked) return;
    _worked = true;
    final enough = Completer<void>();
    final patience = Timer(lastWorkPatience, () => _enough = enough);
    await Future.any([_reported(work), enough.future]);
    patience.cancel();
    _enough = null;
  }

  static Future<void> _reported(Future<void> Function() work) async {
    try {
      await work();
    } catch (error, stack) {
      FlutterError.reportError(
        FlutterErrorDetails(
          exception: error,
          stack: stack,
          library: 'caney',
          context: ErrorDescription('while an app did its last work'),
        ),
      );
    }
  }

  /// The root whose main window the app made is gone, and what it described with it.
  void forget() {
    WidgetsBinding.instance.removeObserver(this);
    lastWork = null;
    _worked = false;
  }

  /// The very last, for 3 seconds at most: the app ends after it.
  Future<void> leave() => _all(leaving, const Duration(seconds: 3));

  /// What the app does at every end: 3 seconds at most.
  Future<void> settle() async {
    await _all(placesKept, const Duration(seconds: 2));
    await appEnd.settle();
  }

  // One that fails or takes too long does not hold the end up.
  static Future<void> _all(Set<Future<void> Function()> works, Duration most) =>
      Future.wait([
        for (final work in works.toList())
          Future.sync(work).catchError((Object _) {}),
      ]).timeout(most, onTimeout: () => const []);
}
