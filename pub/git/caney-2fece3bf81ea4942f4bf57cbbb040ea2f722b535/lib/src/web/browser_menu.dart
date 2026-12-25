import 'package:flutter/gestures.dart' show kSecondaryButton;
import 'package:flutter/widgets.dart';

import 'browser_menu_io.dart'
    if (dart.library.js_interop) 'browser_menu_web.dart';

export 'browser_menu_io.dart'
    if (dart.library.js_interop) 'browser_menu_web.dart'
    show holdBrowserMenu;

/// Around what opens a menu of the app's with the right button, so that the browser's own does not open too.
class NoBrowserMenu extends StatelessWidget {
  const NoBrowserMenu({super.key, required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context) => Listener(
    onPointerDown: (event) {
      if (event.buttons & kSecondaryButton != 0) holdBrowserMenu(context);
    },
    child: child,
  );
}
