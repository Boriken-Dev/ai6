import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

/// What a plot does with the pointers over it.
abstract interface class PlotPointers {
  /// Whether a drag of one pointer that began at [from] and has gone [by] is the plot's. One that is not goes on to what is
  /// around the plot, as a page that scrolls.
  bool claims(Offset from, Offset by, {required bool trackpad});

  /// One pointer drags, having pressed at [from].
  void dragStart(Offset from);
  void dragTo(Offset at);
  void dragEnd();

  /// Two pointers, or a trackpad, moved the plot by [by] and made it [scale] times as large at [at].
  void transform(Offset at, Offset by, double scale);

  void tap(Offset at);

  /// The mouse is at [at], or is not over the plot.
  void hover(Offset? at);

  /// What a wheel does here; null where it does nothing, and is for what is around the plot.
  VoidCallback? wheelPan(Offset at, Offset by);
  VoidCallback? wheelZoom(Offset at, double scale);
}

/// Listens to every pointer over [child] for one plot. Offsets are its own.
class PlotRegion extends StatelessWidget {
  const PlotRegion({
    super.key,
    required this.pointers,
    this.cursor = MouseCursor.defer,
    required this.child,
  });

  final PlotPointers pointers;
  final MouseCursor cursor;
  final Widget child;

  void _signal(PointerSignalEvent event) {
    final at = event.localPosition;
    VoidCallback? does;
    if (event is PointerScaleEvent) {
      does = pointers.wheelZoom(at, event.scale);
    } else if (event is PointerScrollEvent) {
      final keys = HardwareKeyboard.instance;
      var by = event.scrollDelta;
      if (keys.isControlPressed || keys.isMetaPressed) {
        does = pointers.wheelZoom(
          at,
          math.exp(-by.dy / kDefaultMouseScrollToScaleFactor),
        );
      } else {
        // A wheel turns one way; Shift turns it sideways, as in any scroll view.
        if (keys.isShiftPressed && by.dx == 0) by = Offset(by.dy, 0);
        does = pointers.wheelPan(at, by);
      }
    }
    if (does != null) {
      GestureBinding.instance.pointerSignalResolver.register(
        event,
        (_) => does!(),
      );
    }
  }

  @override
  Widget build(BuildContext context) => MouseRegion(
    cursor: cursor,
    onHover: (event) => pointers.hover(event.localPosition),
    onExit: (_) => pointers.hover(null),
    child: Listener(
      onPointerSignal: _signal,
      child: RawGestureDetector(
        behavior: HitTestBehavior.opaque,
        excludeFromSemantics: true,
        gestures: {
          PlotDragRecognizer:
              GestureRecognizerFactoryWithHandlers<PlotDragRecognizer>(
                () => PlotDragRecognizer(debugOwner: this),
                (recognizer) => recognizer
                  ..pointers = pointers
                  ..gestureSettings = MediaQuery.maybeGestureSettingsOf(
                    context,
                  ),
              ),
          TapGestureRecognizer:
              GestureRecognizerFactoryWithHandlers<TapGestureRecognizer>(
                () => TapGestureRecognizer(debugOwner: this),
                (recognizer) =>
                    recognizer
                      ..onTapUp = ((details) =>
                          pointers.tap(details.localPosition)),
              ),
        },
        child: child,
      ),
    ),
  );
}

/// One pointer's drag where the plot claims it, two pointers' or a trackpad's pan and pinch.
///
/// Flutter's own scale recogniser takes any drag, so a page under a plot would not scroll from it.
class PlotDragRecognizer extends OneSequenceGestureRecognizer {
  PlotDragRecognizer({super.debugOwner})
    : super(allowedButtonsFilter: (buttons) => buttons == kPrimaryButton);

  late PlotPointers pointers;

  final _down = <int, Offset>{}, _now = <int, Offset>{};
  bool _accepted = false, _one = false;

  /// The middle of the pointers and how far they are from it, as last told.
  Offset _focal = Offset.zero;
  double _spread = 0;

  // A trackpad's gesture so far.
  Offset _pan = Offset.zero;
  double _scale = 1;

  @override
  void addAllowedPointer(PointerDownEvent event) {
    super.addAllowedPointer(event);
    _down[event.pointer] = _now[event.pointer] = event.localPosition;
    if (_accepted) {
      resolve(GestureDisposition.accepted);
      _endOne();
    }
    _measure();
  }

  @override
  void addAllowedPointerPanZoom(PointerPanZoomStartEvent event) {
    super.addAllowedPointerPanZoom(event);
    startTrackingPointer(event.pointer, event.transform);
    _focal = event.localPosition;
    _pan = Offset.zero;
    _scale = 1;
  }

  void _endOne() {
    if (_one) pointers.dragEnd();
    _one = false;
  }

  void _measure() {
    if (_now.isEmpty) return;
    _focal = _now.values.reduce((a, b) => a + b) / _now.length.toDouble();
    _spread =
        _now.values.fold(0.0, (sum, at) => sum + (at - _focal).distance) /
        _now.length;
  }

  void _accept() {
    _accepted = true;
    resolve(GestureDisposition.accepted);
  }

  @override
  void handleEvent(PointerEvent event) {
    if (event is PointerPanZoomUpdateEvent) {
      _trackpad(event);
    } else if (event is PointerMoveEvent && _now.containsKey(event.pointer)) {
      _now[event.pointer] = event.localPosition;
      _moved(event);
    } else if (event is PointerUpEvent || event is PointerCancelEvent) {
      _now.remove(event.pointer);
      _down.remove(event.pointer);
      _measure();
      if (_now.isEmpty) _endOne();
    }
    stopTrackingIfPointerNoLongerDown(event);
  }

  void _moved(PointerMoveEvent event) {
    final slop = computeHitSlop(event.kind, gestureSettings);
    if (_now.length > 1) {
      if (!_accepted) {
        final moved = _now.keys.any(
          (each) => (_now[each]! - _down[each]!).distance > slop,
        );
        if (!moved) return;
        _accept();
      }
      final focal = _focal, spread = _spread;
      _measure();
      pointers.transform(
        _focal,
        _focal - focal,
        spread > 1 && _spread > 1 ? _spread / spread : 1,
      );
      return;
    }
    final at = event.localPosition, from = _down[event.pointer]!;
    if (!_accepted) {
      final by = at - from;
      if (math.max(by.dx.abs(), by.dy.abs()) <= slop ||
          !pointers.claims(from, by, trackpad: false)) {
        return;
      }
      _accept();
      _one = true;
      pointers.dragStart(from);
    }
    // The finger that is left of two goes on moving the plot.
    if (_one) {
      pointers.dragTo(at);
    } else {
      pointers.transform(at, at - _focal, 1);
    }
    _focal = at;
  }

  void _trackpad(PointerPanZoomUpdateEvent event) {
    final pan = event.localPan;
    if (!_accepted) {
      final pinched = (event.scale - 1).abs() > 0.05;
      final slop = computeHitSlop(PointerDeviceKind.trackpad, gestureSettings);
      if (!pinched &&
          (math.max(pan.dx.abs(), pan.dy.abs()) <= slop ||
              !pointers.claims(event.localPosition, pan, trackpad: true))) {
        return;
      }
      _accept();
    }
    pointers.transform(
      event.localPosition,
      pan - _pan,
      _scale > 0 && event.scale > 0 ? event.scale / _scale : 1,
    );
    _pan = pan;
    _scale = event.scale;
  }

  @override
  void rejectGesture(int pointer) {
    _now.remove(pointer);
    _down.remove(pointer);
    _measure();
    stopTrackingPointer(pointer);
  }

  @override
  void didStopTrackingLastPointer(int pointer) {
    if (!_accepted) resolve(GestureDisposition.rejected);
    _endOne();
    _accepted = false;
    _now.clear();
    _down.clear();
  }

  @override
  void dispose() {
    // The plot is going: nobody is told that its drag ended.
    _one = false;
    super.dispose();
  }

  @override
  String get debugDescription => 'plot drag';
}

/// How much nearer a key takes a plot; 0 shows all of it, null is another key.
double? zoomOf(KeyEvent event) => switch (event.character) {
  '+' || '=' => 1.5,
  '-' => 1 / 1.5,
  '0' => 1e-300,
  _ => null,
};
