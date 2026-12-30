import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/widgets.dart';

import '../presence/flutter_touches.dart'
    if (dart.library.js_interop) '../presence/browser_touches.dart';
import '../text_marks.dart';
import 'platform_io.dart' if (dart.library.js_interop) 'platform_web.dart';
import 'way_out.dart';

/// The lock of a [PointerLockArea]. Its value is whether the pointer is locked: what is true, not what was asked.
abstract interface class PointerLock implements ValueListenable<bool> {
  /// The lock of the [PointerLockArea] around [context].
  static PointerLock of(BuildContext context) =>
      context.findAncestorStateOfType<_PointerLockAreaState>()!._lock;

  /// Whether this system has a way to lock the pointer.
  bool get available;

  /// Asks for the lock; call it in the person's click. A refusal leaves the value as it is.
  void request();

  /// Gives the pointer back.
  void release();
}

/// How a system locks the pointer.
abstract interface class PointerHold {
  bool get available;

  /// Locks the pointer over [area] of the view [viewId]. [onLocked] is told each change and a refusal, [onMotion] each motion in
  /// logical pixels.
  void lock(
    int viewId,
    Rect area, {
    required ValueChanged<bool> onLocked,
    required ValueChanged<Offset> onMotion,
  });

  /// Gives the pointer back, or withdraws what was asked. The callbacks of [lock] hear no more.
  void release();

  /// The app got an event of the pointer.
  void pointerEvent();
}

/// This system's; replaced in caney's tests.
PointerHold pointerHold = createPointerHold();

/// Keeps the pointer where it is, hidden, and tells how it is moved, while [PointerLock.of] says so.
///
/// The lock ends with [PointerLock.release], with Ctrl+Alt+Shift+Escape (in a browser with Escape alone), as the focus leaves
/// [child], as the window stops being the active one and as the widget goes.
class PointerLockArea extends StatefulWidget {
  const PointerLockArea({
    super.key,
    required this.onMotion,
    required this.child,
  });

  /// How far the pointer was moved, in logical pixels, with the system's own speed and acceleration. Only while locked.
  final ValueChanged<Offset> onMotion;
  final Widget child;

  @override
  State<PointerLockArea> createState() => _PointerLockAreaState();
}

class _PointerLockAreaState extends State<PointerLockArea>
    with WidgetsBindingObserver {
  static _PointerLockAreaState? _holder;

  late final _lock = _Lock(this);

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  void _request() {
    if (_holder == this) return;
    _holder?._release();
    final box = context.findRenderObject()! as RenderBox;
    _holder = this;
    WayOut.addListener(_release);
    GestureBinding.instance.pointerRouter.addGlobalRoute(_pointer);
    pointerHold.lock(
      View.of(context).viewId,
      box.localToGlobal(Offset.zero) & box.size,
      onLocked: _changed,
      onMotion: (delta) {
        // Where the system tells it past Flutter, nothing else says that the person is there.
        appTouches.touched();
        if (_lock.value) widget.onMotion(delta);
      },
    );
  }

  void _pointer(PointerEvent event) => pointerHold.pointerEvent();

  void _changed(bool locked) {
    if (_holder != this) return;
    if (!locked) _end();
    _lock.value = locked;
  }

  void _end() {
    _holder = null;
    WayOut.removeListener(_release);
    GestureBinding.instance.pointerRouter.removeGlobalRoute(_pointer);
  }

  void _release() {
    if (_holder != this) return;
    pointerHold.release();
    _changed(false);
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state != AppLifecycleState.resumed) _release();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    if (_holder == this) {
      _end();
      pointerHold.release();
    }
    _lock.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => NotSelectable(child: _built(context));

  Widget _built(BuildContext context) => Focus(
    canRequestFocus: false,
    skipTraversal: true,
    onFocusChange: (has) {
      if (!has) _release();
    },
    child: ValueListenableBuilder(
      valueListenable: _lock,
      // Over the child, so that no cursor of the child's is shown while the pointer is locked.
      builder: (context, locked, child) => Stack(
        alignment: Alignment.topLeft,
        fit: StackFit.passthrough,
        children: [
          child!,
          if (locked)
            const Positioned.fill(
              child: MouseRegion(
                cursor: SystemMouseCursors.none,
                opaque: false,
                hitTestBehavior: HitTestBehavior.translucent,
              ),
            ),
        ],
      ),
      child: widget.child,
    ),
  );
}

final class _Lock extends ValueNotifier<bool> implements PointerLock {
  _Lock(this._area) : super(false);

  final _PointerLockAreaState _area;

  @override
  bool get available => pointerHold.available;

  @override
  void request() {
    if (available) _area._request();
  }

  @override
  void release() => _area._release();
}
