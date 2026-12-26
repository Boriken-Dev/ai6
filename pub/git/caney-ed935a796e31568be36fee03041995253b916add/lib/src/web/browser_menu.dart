import 'package:flutter/gestures.dart' show kSecondaryButton;
import 'package:flutter/rendering.dart';
import 'package:flutter/widgets.dart';

import 'browser_menu_io.dart'
    if (dart.library.js_interop) 'browser_menu_web.dart';

export 'browser_menu_io.dart'
    if (dart.library.js_interop) 'browser_menu_web.dart'
    show holdBrowserMenu;

/// Around what opens a menu of the app's with the right button, so that the browser's own does not open too. Text further in
/// that can be selected keeps the browser's.
class NoBrowserMenu extends StatelessWidget {
  const NoBrowserMenu({super.key, required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context) => Listener(
    behavior: HitTestBehavior.translucent,
    onPointerDown: (event) {
      if (event.buttons & kSecondaryButton != 0 && !_onText(context, event)) {
        holdBrowserMenu(context);
      }
    },
    child: child,
  );

  static bool _onText(BuildContext context, PointerEvent event) {
    final hit = HitTestResult();
    WidgetsBinding.instance.hitTestInView(hit, event.position, event.viewId);
    final here = context.findRenderObject();
    final outside = SelectionContainer.maybeOf(context);
    return hit.path
        .map((each) => each.target)
        .takeWhile((each) => each != here)
        .any(
          (each) => switch (each) {
            RenderEditable() => true,
            RenderParagraph(:final registrar?) => registrar != outside,
            _ => false,
          },
        );
  }
}
