import 'package:flutter/foundation.dart';

/// Whether a key of the phone's row is held: for the [next] key, or until it is pressed again.
enum Hold { off, next, kept }

/// The Ctrl and Alt a person holds with the row of keys, whose on-screen keyboard has none.
final class HeldKeys extends ChangeNotifier {
  Hold get ctrl => _ctrl;
  Hold _ctrl = Hold.off;
  Hold get alt => _alt;
  Hold _alt = Hold.off;

  bool get any => _ctrl != Hold.off || _alt != Hold.off;

  void pressCtrl() {
    _ctrl = _after(_ctrl);
    notifyListeners();
  }

  void pressAlt() {
    _alt = _after(_alt);
    notifyListeners();
  }

  static Hold _after(Hold hold) => Hold.values[(hold.index + 1) % 3];

  /// A key was typed with them.
  void used() {
    if (_ctrl != Hold.next && _alt != Hold.next) return;
    if (_ctrl == Hold.next) _ctrl = Hold.off;
    if (_alt == Hold.next) _alt = Hold.off;
    notifyListeners();
  }

  void letGo() {
    if (!any) return;
    _ctrl = _alt = Hold.off;
    notifyListeners();
  }
}
