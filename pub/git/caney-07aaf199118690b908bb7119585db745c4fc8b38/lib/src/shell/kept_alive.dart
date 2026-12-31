import 'package:material_ui/material_ui.dart';

/// [child], built when first shown and kept alive from then on.
///
/// While [shown] is false the child stays laid out at the size it would have, so a surface sized
/// from its constraints keeps its size; it is not painted, its tickers are off, and it takes no
/// pointer, no focus and is not read out. It is never wrapped in an [Offstage], which would not
/// lay it out.
class KeptAlive extends StatefulWidget {
  const KeptAlive({super.key, required this.shown, required this.child});

  /// Whether the child is in front.
  final bool shown;

  final Widget child;

  /// Whether the widget at [context] is in front: no [KeptAlive] above it hides it.
  static bool shownOf(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<_Front>()?.shown ?? true;

  @override
  State<KeptAlive> createState() => _KeptAliveState();
}

class _KeptAliveState extends State<KeptAlive> {
  late bool _built = widget.shown;

  @override
  void didUpdateWidget(KeptAlive old) {
    super.didUpdateWidget(old);
    if (widget.shown) _built = true;
  }

  @override
  Widget build(BuildContext context) {
    if (!_built) return const SizedBox.shrink();
    return InFront(shown: widget.shown, child: widget.child);
  }
}

/// [child], built and laid out always; while [shown] is false it is not painted, its tickers are off,
/// and it takes no pointer, no focus and is not read out. Private to the package.
class InFront extends StatelessWidget {
  const InFront({
    super.key,
    required this.shown,
    this.focusable = true,
    required this.child,
  });

  /// Whether [child] is in front; while it is, [focusable] says whether it takes the focus.
  final bool shown, focusable;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final shown = this.shown && KeptAlive.shownOf(context);
    return _Front(
      shown: shown,
      child: TickerMode(
        enabled: shown,
        child: ExcludeFocus(
          excluding: !shown || !focusable,
          child: ExcludeSemantics(
            excluding: !shown,
            child: IgnorePointer(
              ignoring: !shown,
              child: Opacity(opacity: shown ? 1 : 0, child: child),
            ),
          ),
        ),
      ),
    );
  }
}

class _Front extends InheritedWidget {
  const _Front({required this.shown, required super.child});

  final bool shown;

  @override
  bool updateShouldNotify(_Front old) => shown != old.shown;
}
