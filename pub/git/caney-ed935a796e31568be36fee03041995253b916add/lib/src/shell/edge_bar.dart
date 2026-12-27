import 'dart:async';

import 'package:flutter/gestures.dart' show PointerDeviceKind;
import 'package:flutter/widgets.dart';

/// A bar over [child] that goes away while [hides] is true, for a film or another computer's screen that fills the window: it comes
/// back as the pointer touches the top edge, a finger is pulled down from there, or the keyboard goes into it, and hides again [after]
/// a pause. With [hides] false it stands above [child], which has the rest of the room.
///
/// [child] keeps its state between the two. The bar never hides from a person who uses a screen reader.
class EdgeBar extends StatefulWidget {
  const EdgeBar({
    super.key,
    required this.bar,
    required this.hides,
    this.after = const Duration(seconds: 2),
    required this.child,
  });

  final Widget bar;
  final bool hides;

  /// How long the bar stays once neither the pointer nor the keyboard is in it.
  final Duration after;

  final Widget child;

  @override
  State<EdgeBar> createState() => _EdgeBarState();
}

class _EdgeBarState extends State<EdgeBar> with SingleTickerProviderStateMixin {
  // The pointer cannot go past the edge of a screen, so a full screen window needs no more than this.
  static const _edge = 2.0;
  static const _fingerEdge = 24.0;

  late final _shown = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 160),
    value: 1,
  );
  Timer? _timer;
  bool _over = false, _focused = false, _reader = false;
  int? _finger;

  bool get _held => !widget.hides || _over || _focused || _reader;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _reader = MediaQuery.maybeAccessibleNavigationOf(context) ?? false;
    _show();
  }

  @override
  void didUpdateWidget(EdgeBar oldWidget) {
    super.didUpdateWidget(oldWidget);
    // Shown as it begins to hide, so that the person sees where it goes.
    if (oldWidget.hides != widget.hides) _show();
  }

  @override
  void dispose() {
    _timer?.cancel();
    _shown.dispose();
    super.dispose();
  }

  void _show() {
    _go(1);
    _timer?.cancel();
    _timer = _held ? null : Timer(widget.after, () => _go(0));
  }

  void _go(double to) {
    if (MediaQuery.maybeDisableAnimationsOf(context) ?? false) {
      _shown.value = to;
    } else {
      _shown.animateTo(to, curve: Curves.easeOut);
    }
  }

  void _hold({bool? over, bool? focused}) {
    _over = over ?? _over;
    _focused = focused ?? _focused;
    _show();
  }

  @override
  Widget build(BuildContext context) => Listener(
    onPointerHover: (event) {
      if (event.localPosition.dy <= _edge) _show();
    },
    onPointerDown: (event) {
      if (event.kind == PointerDeviceKind.touch &&
          event.localPosition.dy <= _fingerEdge) {
        _finger = event.pointer;
      }
    },
    onPointerMove: (event) {
      if (event.pointer != _finger ||
          event.localPosition.dy < 2 * _fingerEdge) {
        return;
      }
      _finger = null;
      _show();
    },
    child: ClipRect(
      child: CustomMultiChildLayout(
        delegate: _Layout(shown: _shown, over: widget.hides),
        children: [
          LayoutId(id: _Part.child, child: widget.child),
          LayoutId(
            id: _Part.bar,
            child: Focus(
              canRequestFocus: false,
              skipTraversal: true,
              onFocusChange: (focused) => _hold(focused: focused),
              child: MouseRegion(
                onEnter: (_) => _hold(over: true),
                onExit: (_) => _hold(over: false),
                child: widget.bar,
              ),
            ),
          ),
        ],
      ),
    ),
  );
}

enum _Part { child, bar }

class _Layout extends MultiChildLayoutDelegate {
  _Layout({required this.shown, required this.over}) : super(relayout: shown);

  final Animation<double> shown;
  final bool over;

  @override
  void performLayout(Size size) {
    final bar = layoutChild(
      _Part.bar,
      BoxConstraints(
        minWidth: size.width,
        maxWidth: size.width,
        maxHeight: size.height,
      ),
    ).height;
    final above = over ? 0.0 : bar;
    layoutChild(
      _Part.child,
      BoxConstraints.tight(Size(size.width, size.height - above)),
    );
    positionChild(_Part.child, Offset(0, above));
    positionChild(_Part.bar, Offset(0, over ? -bar * (1 - shown.value) : 0));
  }

  @override
  bool shouldRelayout(_Layout oldDelegate) =>
      over != oldDelegate.over || shown != oldDelegate.shown;
}
