import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

import '../text_marks.dart';
import 'platform_io.dart' if (dart.library.js_interop) 'platform_web.dart';
import 'way_out.dart';

/// Who has the keys a system takes for itself.
enum SystemKeys {
  /// The system: no [SystemKeysArea] has the focus, or the person took the keys back.
  free,

  /// The app.
  held,

  /// The system, until the window is full screen: here the keys can be held only there.
  needsFullScreen,

  /// The system, always: nothing here lets an app have them.
  unavailable,
}

/// How a system's keys are taken and given back. Its value is what is true.
abstract class KeyHold extends ValueNotifier<SystemKeys> {
  KeyHold(super.value);

  /// Whether the app's lifecycle says if its window is the active one. Where it does not, [value] is [SystemKeys.held] only while
  /// the window is, and [hold] may be called for one that is not.
  bool get lifecycleTells => true;

  /// Takes the keys for the window of the view [viewId].
  void hold(int viewId);

  /// Gives them back, with a key-up for each key taken that is down.
  void letGo();
}

/// This system's; replaced in caney's tests.
KeyHold keyHold = createKeyHold();

/// Who has the system's keys now.
ValueListenable<SystemKeys> get systemKeys => keyHold;

/// While the focus is inside [child] and its window is the active one, the keys the system takes for itself go to [child].
///
/// They are given back as the focus leaves, the window stops being the active one or the widget goes, and by Ctrl+Alt+Shift+Escape,
/// which the app cannot turn off: then they stay with the system until the focus or the window comes back, or [child] is pressed.
/// [systemKeys] says whether the app has them.
class SystemKeysArea extends StatefulWidget {
  const SystemKeysArea({super.key, this.enabled = true, required this.child});

  /// Whether the keys are asked for at all.
  final bool enabled;
  final Widget child;

  /// Asks for the keys again after the person took them back, where the focus is still inside an area: for a button beside the view.
  /// A press on the area does the same.
  static void askAgain() {
    for (final area in [..._SystemKeysAreaState._areas]) {
      if (area._focused) area._back();
    }
  }

  @override
  State<SystemKeysArea> createState() => _SystemKeysAreaState();
}

class _SystemKeysAreaState extends State<SystemKeysArea>
    with WidgetsBindingObserver {
  static _SystemKeysAreaState? _holder;
  static final _areas = <_SystemKeysAreaState>{};

  bool _focused = false;
  bool _out = false;
  int? _view;

  @override
  void initState() {
    super.initState();
    _areas.add(this);
    WidgetsBinding.instance.addObserver(this);
  }

  // Beside the focus, which an app may tell its FocusManager to keep.
  @override
  void didChangeAppLifecycleState(AppLifecycleState state) => _back();

  bool get _active =>
      !keyHold.lifecycleTells ||
      (WidgetsBinding.instance.lifecycleState ?? AppLifecycleState.resumed) ==
          AppLifecycleState.resumed;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final view = View.of(context).viewId;
    if (view == _view) return;
    _view = view;
    if (_holder == this) {
      scheduleMicrotask(() {
        if (_holder == this) _letGo();
        _update();
      });
    }
  }

  @override
  void didUpdateWidget(SystemKeysArea oldWidget) {
    super.didUpdateWidget(oldWidget);
    // The value's listeners may build, which the tree does not allow now.
    if (oldWidget.enabled != widget.enabled) scheduleMicrotask(_update);
  }

  void _update() {
    final wanted = mounted && widget.enabled && _focused && _active && !_out;
    if (wanted == (_holder == this)) return;
    if (!wanted) return _letGo();
    _holder?._letGo();
    _holder = this;
    WayOut.addListener(_takeOut);
    keyHold.hold(_view!);
  }

  void _letGo() {
    _holder = null;
    WayOut.removeListener(_takeOut);
    keyHold.letGo();
  }

  void _takeOut() {
    _out = true;
    _update();
  }

  void _back() {
    _out = false;
    _update();
  }

  @override
  void dispose() {
    _areas.remove(this);
    WidgetsBinding.instance.removeObserver(this);
    if (_holder == this) scheduleMicrotask(_update);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => NotSelectable(child: _built(context));

  Widget _built(BuildContext context) => Listener(
    behavior: HitTestBehavior.translucent,
    onPointerDown: (_) => _back(),
    child: Focus(
      canRequestFocus: false,
      skipTraversal: true,
      onFocusChange: (has) {
        _focused = has;
        _back();
      },
      child: widget.child,
    ),
  );
}
