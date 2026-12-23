import 'package:flutter/foundation.dart';

/// Why the process cannot show a toast and hear its click, or null. Only an answer that cannot change is kept: no window yet, or a
/// failure that may pass, is asked again at the next read.
final class ToastReadiness {
  /// [_window] finds the main window (0 for none). [_prepare] does what a toast needs once there is one and says why it cannot, and
  /// whether that [lasts] for the process; being ready always does.
  ToastReadiness(this._window, this._prepare);

  final int Function() _window;
  final ({String? reason, bool lasts}) Function(int window) _prepare;
  ({String? reason})? _kept;

  String? get reason {
    if (_kept case final kept?) return kept.reason;
    final window = _window();
    if (window == 0) return noWindow;
    final answer = _prepare(window);
    if (answer.reason == null || answer.lasts) _kept = (reason: answer.reason);
    return answer.reason;
  }

  static const noWindow =
      'The app has no window of Flutter\'s for a clicked notice to bring to the front.';
}

/// The clicks of the toasts shown, by the address of their `IUnknown`.
final class ToastClicks {
  final _clicks = <int, VoidCallback>{};
  // Clicks that came while a show was under way, for a toast it had not named yet.
  final _early = <int>[];
  int _showing = 0;

  /// A show begins: a click may come before [shown] says whose toast it is.
  void begin() => _showing++;

  /// A show has ended, shown or not. With none left under way, the early clicks are dropped: their toasts were let go, and their
  /// addresses may name a toast shown later.
  void end() {
    if (--_showing == 0) _early.clear();
  }

  /// The toast [identity] is shown: its click calls [onActivated], at once when it came already.
  void shown(int identity, VoidCallback onActivated) {
    _clicks[identity] = onActivated;
    if (_early.remove(identity)) onActivated();
  }

  /// The toast [identity] is let go: its click does nothing.
  void forget(int identity) => _clicks.remove(identity);

  /// The toast [identity] was clicked.
  void clicked(int identity) {
    final click = _clicks[identity];
    if (click != null) {
      click();
    } else if (_showing > 0) {
      _early.add(identity);
      if (_early.length > 16) _early.removeAt(0);
    }
  }
}
