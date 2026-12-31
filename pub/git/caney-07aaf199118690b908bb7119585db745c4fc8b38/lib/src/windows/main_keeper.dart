import 'dart:async';

import 'package:flutter/foundation.dart';

import 'app_life.dart';
import 'close_guard.dart' show closeGuards;
import 'main_show.dart';
import 'main_show_io.dart'
    if (dart.library.js_interop) 'main_show_web.dart'
    as platform;
import 'main_window.dart';

/// Stands in for the system in caney's own tests.
@visibleForTesting
MainShow? mainShowForTesting;

/// How long a window that starts hidden waits to be told that the person can get it back ([AppLife.reachable]), before it is minimised.
const reachPatience = Duration(seconds: 10);

// How long after caney minimised the window, or showed it again, the system's word that it is minimised is taken for an old one.
const _wordPatience = Duration(seconds: 2);

// How long a window manager may take to mark a window that the system already says is minimised.
const _markPatience = Duration(milliseconds: 200);

/// The main window, on the screen or away.
///
/// Away is what the person or the app asked for: the window is hidden where the person can get it back without it, minimised elsewhere, and it
/// goes from one to the other as that changes, until somebody has the window back.
final class MainKeeper implements MainWindowHandle {
  MainKeeper({
    required this.view,
    required this.isMinimized,
    required this.minimizeWindow,
    this.titleWindow,
    this._title = '',
    required bool startShown,
    this._closing = MainClosing.quits,
    this._minimizeHides = false,
    this.closes = false,
  }) {
    _show.listen(() {
      if (!_shown.value) show();
    });
    appLife
      ..main = this
      ..reachable.addListener(_settle);
    if (startShown) return;
    _putAway = true;
    _show.holdBack(view);
    _shown.value = false;
    _away = true;
    if (appLife.reachable.value != true) {
      _patience = Timer(reachPatience, () {
        _patience = null;
        _settle();
      });
    }
  }

  final int view;
  final bool Function() isMinimized;
  final void Function() minimizeWindow;
  final void Function(String title)? titleWindow;

  /// Whether a closing that does not hide it runs `onClosed`, and so it cannot be set to hide.
  final bool closes;

  String _title;
  bool _minimizeHides;
  MainClosing _closing;
  final MainShow _show = mainShowForTesting ?? platform.createMainShow();
  final _shown = ValueNotifier(true);
  final _whenShown = <void Function()>[];
  final _hiding = <void Function()>{};
  Timer? _patience;
  bool _away = false, _gone = false;

  // Whether it was put off the screen and nobody has had it back, and whether by the person's minimise.
  bool _putAway = false, _byPerson = false;

  // Whether caney minimised it, and whether the system said so: Wayland does not.
  bool _minimized = false, _saysMinimized = false;

  // What [changed] last saw: whether the system said minimised, which it may still do a while after a window is shown again,
  // and whether that was taken for a minimise.
  bool _wasMinimized = false, _seenMinimized = false;

  // Whether caney minimised it while it was still on its way back to be hidden: it is told as no longer minimised before
  // it is told as minimised by that, and nobody has taken it.
  bool _onItsWay = false;

  // Under way while the system's word that the window is minimised is an old one: of caney's own minimise, or of one from
  // before the window was shown again. The other one waits for a window manager's mark.
  Timer? _owed, _again;

  @override
  ValueListenable<bool> get shown => _shown;

  @override
  String get title => _title;

  @override
  void setTitle(String title) {
    if (_gone) return;
    titleWindow?.call(_title = title);
  }

  @override
  bool get minimizeHides => _minimizeHides;

  @override
  set minimizeHides(bool value) {
    _minimizeHides = value;
    _letBe();
  }

  // What the person's minimise put away is a minimised window like any other once the setting is off and it is on the screen.
  void _letBe() {
    if (_byPerson && !_minimizeHides && _shown.value) _away = _putAway = false;
  }

  @override
  MainClosing get closing => _closing;

  @override
  set closing(MainClosing value) {
    assert(
      value == MainClosing.quits || !closes,
      'a window that hides is not closed',
    );
    _closing = value;
  }

  // While a question about the window is open, or the app is being quit, what the person does leaves it on the screen.
  bool get _stays =>
      appLife.stage.value != LifeStage.on || closeGuards.isAsking(view);

  /// Whether closing is the window's to answer, not the app's end: it hides then, unless it has to stay.
  bool hideForClosing() {
    if (_closing != MainClosing.hides) return false;
    if (!_stays) hide();
    return true;
  }

  /// The person minimised the window. The news may come late, when the window has been raised again.
  void minimizedByPerson() {
    if (!_minimizeHides || !_shown.value || !isMinimized() || _stays) return;
    hide();
    _byPerson = true;
  }

  /// Whether it is closed.
  bool get isGone => _gone;

  /// Whether [hide] or a start that shows no window has it off the screen: hidden, or minimised where it cannot be hidden.
  bool get isHidden => !_shown.value || _putAway && isMinimized();

  /// Calls [hidden] each time [hide] puts it away, until the answer is called.
  void Function() watchHide(void Function() hidden) {
    _hiding.add(hidden);
    return () => _hiding.remove(hidden);
  }

  /// Runs [work] now, or once a window that started hidden is on the screen. One that is minimised is not.
  void whenShown(void Function() work) =>
      _shown.value ? work() : _whenShown.add(work);

  void _settle() {
    if (!_away || _gone) return;
    if (appLife.reachable.value == true) {
      _patience?.cancel();
      _patience = null;
      if (!_shown.value) return;
      // The person took it back meanwhile.
      if (!isMinimized()) {
        _away = false;
        return;
      }
      _show.hide(view);
      _shown.value = false;
    } else if (!_shown.value && _patience == null) {
      _showMinimized();
      _letBe();
    }
  }

  void _back() {
    _putAway = _onItsWay = false;
    _shown.value = true;
    _minimized = _saysMinimized = false;
    for (final work in _whenShown.toList()) {
      work();
    }
    _whenShown.clear();
  }

  // What waits in [_whenShown] waits on: maximising would put the window on the screen.
  void _showMinimized() {
    _minimized = true;
    _onItsWay = _show.unminimizesToHide && isMinimized();
    if (_onItsWay) _wasMinimized = true;
    _owe();
    _show.show(view, minimized: true);
    _shown.value = true;
    _saysMinimized = isMinimized();
  }

  void _minimize() {
    // Before the call: a window that was never drawn says at once that it is minimised.
    _minimized = true;
    _owe();
    if (!_show.minimize(view)) minimizeWindow();
    _saysMinimized = isMinimized();
  }

  void _owe([void Function()? after]) {
    _owed?.cancel();
    _owed = Timer(_wordPatience, after ?? () {});
  }

  // The app wants the window on the screen: a minimise by the person that nothing has told of yet is overtaken.
  void _overtake() {
    _again?.cancel();
    if (!_shown.value) return;
    // One that was not minimised and still is after that was minimised since. One that was may be on its way back, slowly.
    _owe(isMinimized() ? null : _stillAway);
  }

  void _stillAway() {
    if (_seenMinimized && !_minimized) minimizedByPerson();
  }

  /// The window says that something of it changed.
  void changed() {
    if (_gone) return;
    final minimized = isMinimized(), was = _wasMinimized;
    _wasMinimized = minimized;
    // Owed until the system has said it and taken it back.
    final owed = minimized && (_owed?.isActive ?? false);
    if (was && !minimized) _owed?.cancel();
    // Where the state alone tells of the person's minimise. Asked only while that matters, and again at each change while
    // the answer is no.
    final taken =
        minimized && (!_minimizeHides || _show.isMinimizedByPerson(view));
    final became = taken && !_seenMinimized;
    _seenMinimized = taken;
    if (minimized && !was && !taken) {
      _again?.cancel();
      _again = Timer(_markPatience, changed);
    }
    if (minimized && !was) _onItsWay = false;
    if (!_shown.value) return;
    if (minimized) {
      _saysMinimized = true;
      if (became && !owed && !_minimized) minimizedByPerson();
    } else if (_saysMinimized && !_onItsWay) {
      // The person has it back.
      _taken();
      _back();
    }
  }

  void _taken() {
    _away = _putAway = false;
    _patience?.cancel();
    _patience = null;
  }

  @override
  void show() {
    if (_gone) return;
    _taken();
    _overtake();
    if (_shown.value && !_minimized && !isMinimized()) return;
    _show.show(view, minimized: false);
    _back();
  }

  @override
  void hide() {
    if (_gone) return;
    _byPerson = false;
    if (!_shown.value) return;
    _away = _putAway = true;
    _onItsWay = false;
    if (appLife.reachable.value == true) {
      _show.hide(view);
      _shown.value = false;
    } else if (isMinimized()) {
      // By the person: there is nothing to do but to keep it as one that is away.
      _minimized = _saysMinimized = true;
    } else {
      _minimize();
    }
    for (final hidden in _hiding.toList()) {
      hidden();
    }
  }

  @override
  void minimize() {
    if (_gone) return;
    _taken();
    _shown.value ? _minimize() : _showMinimized();
  }

  @override
  Future<bool> raise({String? token}) async {
    if (_gone) return false;
    _taken();
    _overtake();
    final raised = _show.raise(view, token ?? appLife.takeToken());
    _back();
    try {
      return await raised.timeout(
        const Duration(seconds: 2),
        onTimeout: () => false,
      );
    } on Object {
      return false;
    }
  }

  /// The window is closed, and the app may go on.
  void gone() {
    if (_gone) return;
    dispose();
    _shown.value = false;
  }

  void dispose() {
    if (_gone) return;
    _gone = true;
    _taken();
    _owed?.cancel();
    _again?.cancel();
    _whenShown.clear();
    _show.dispose();
    appLife.reachable.removeListener(_settle);
    if (appLife.main == this) appLife.main = null;
  }
}
