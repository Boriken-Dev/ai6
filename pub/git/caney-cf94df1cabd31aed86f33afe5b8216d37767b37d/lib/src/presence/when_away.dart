import 'package:flutter/widgets.dart';

import 'away_rule.dart';
import 'away_watch.dart';
import 'flutter_touches.dart'
    if (dart.library.js_interop) 'browser_touches.dart';
import 'person_here.dart';

/// Calls [onAway] as the person has left and [onBack] as somebody is there again, in turn. One around the whole app is enough.
///
/// Away is from a lock, a sleep, or [after] without a touch on. Back is the unlocking or, while the screen is not locked, the first touch
/// after that. The time goes by the clock on the wall too: a computer that slept so long is away as it wakes, though the system tells of
/// no sleep, and a clock set forward by so much looks the same.
///
/// An app that locks itself does so in [onAway], and never unlocks in [onBack]: that says somebody is there, not who.
class WhenAway extends StatefulWidget {
  const WhenAway({
    super.key,
    required this.after,
    required this.onAway,
    this.onBack,
    required this.child,
  });

  /// How long without a touch, 5 seconds at least; null for a lock and a sleep alone.
  final Duration? after;

  final void Function(AwayReason reason) onAway;

  /// A touch in the app is told at once, one in another program within 5 seconds.
  final VoidCallback? onBack;

  final Widget child;

  @override
  State<WhenAway> createState() => _WhenAwayState();
}

class _WhenAwayState extends State<WhenAway> with WidgetsBindingObserver {
  late final AwayWatch _watch;

  @override
  void initState() {
    super.initState();
    _watch = AwayWatch(
      person: personHere,
      touches: appTouches,
      after: widget.after,
      onAway: (reason) => widget.onAway(reason),
      onBack: () => widget.onBack?.call(),
    );
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void didUpdateWidget(WhenAway oldWidget) {
    super.didUpdateWidget(oldWidget);
    _watch.after = widget.after;
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) =>
      _watch.moved(resumed: state == AppLifecycleState.resumed);

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _watch.end();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.child;
}
