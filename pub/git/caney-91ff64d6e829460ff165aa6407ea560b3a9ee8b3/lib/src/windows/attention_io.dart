import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

/// Whether any window of the app has the keyboard focus, from the app's lifecycle, which a desktop engine keeps for all its windows
/// together. True until the platform has said anything.
ValueListenable<bool> get appAttention => _attention;

final _attention = _LifecycleAttention();

final class _LifecycleAttention extends ChangeNotifier
    with WidgetsBindingObserver
    implements ValueListenable<bool> {
  _LifecycleAttention() {
    _told = value;
    WidgetsBinding.instance.addObserver(this);
  }

  late bool _told;

  @override
  bool get value =>
      (WidgetsBinding.instance.lifecycleState ?? AppLifecycleState.resumed) ==
      AppLifecycleState.resumed;

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (value == _told) return;
    _told = value;
    notifyListeners();
  }
}
