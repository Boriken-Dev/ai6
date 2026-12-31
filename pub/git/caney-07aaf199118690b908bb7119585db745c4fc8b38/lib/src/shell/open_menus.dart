// The menus of caney that are open, and the system's Back before anything else of an app hears of it. No `material_ui` here:
// `windows.dart` imports this.
import 'package:flutter/widgets.dart';

/// A menu of caney while it is open.
abstract interface class OpenMenu {
  /// The route it is on; null above the app's navigator.
  ModalRoute<Object?>? get route;

  /// Whether it leaves a Back to something within it that takes one.
  bool get yields;
  void close();
}

/// The menus open now, the last opened last.
final openMenus = <OpenMenu>[];

/// What closes, at the system's Back, the last opened menu that is in front.
@visibleForTesting
final WidgetsBindingObserver menuBack = _MenuBack();

WidgetsBinding? _watching;

/// Has the open menus asked about a Back before whatever is added to the binding later, such as an app's navigator: none of
/// its `PopScope`s is then told of a Back that closes a menu. For before the app is started; a second call does nothing.
void watchMenuBack() {
  final binding = WidgetsBinding.instance;
  if (identical(binding, _watching)) return;
  binding.addObserver(menuBack);
  _watching = binding;
}

/// Undoes [watchMenuBack].
@visibleForTesting
void unwatchMenuBack() {
  _watching?.removeObserver(menuBack);
  _watching = null;
}

final class _MenuBack with WidgetsBindingObserver {
  @override
  Future<bool> didPopRoute() async {
    for (final menu in openMenus.reversed) {
      if (!menu.yields && inFront(menu.route)) {
        menu.close();
        return true;
      }
    }
    return false;
  }
}

// Whether nothing covers [route], in its navigator or in one around that.
bool inFront(ModalRoute<Object?>? route) {
  while (route != null) {
    if (!route.isCurrent) return false;
    final navigator = route.navigator;
    route = navigator == null ? null : ModalRoute.of(navigator.context);
  }
  return true;
}
