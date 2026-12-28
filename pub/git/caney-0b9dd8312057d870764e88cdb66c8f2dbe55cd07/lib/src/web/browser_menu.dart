import 'package:flutter/gestures.dart' show kSecondaryButton;
import 'package:flutter/rendering.dart';
import 'package:flutter/widgets.dart';

import '../text_marks.dart';
import 'browser_menu_io.dart'
    if (dart.library.js_interop) 'browser_menu_web.dart';

export 'browser_menu_io.dart'
    if (dart.library.js_interop) 'browser_menu_web.dart'
    show holdBrowserMenu, offerCopyToBrowserMenu;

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

  // A field, or words in a region of the app's own between here and them. The regions of caney's own are around
  // everything, and a right press on their words is the menu's.
  static bool _onText(BuildContext context, PointerEvent event) {
    final hit = HitTestResult();
    WidgetsBinding.instance.hitTestInView(hit, event.position, event.viewId);
    final here = context.findRenderObject();
    var words = false;
    var theirs = 0;
    for (final each in hit.path.map((each) => each.target)) {
      if (each == here) break;
      switch (each) {
        case RenderEditable():
          return true;
        case RenderParagraph(registrar: final SelectionRegistrar _):
          words = true;
        case RenderTapRegion(:final groupId) when groupId == SelectableRegion:
          theirs++;
        case RenderMetaData(metaData: TextMark.part):
          theirs--;
        default:
      }
    }
    return words && theirs > 0;
  }
}
