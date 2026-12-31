import 'dart:ffi' hide Size;
import 'dart:math' as math;
import 'dart:ui' show Display, PlatformDispatcher, Rect, Size;

import 'package:flutter/foundation.dart' show visibleForTesting;

import '../files/linux_gtk.dart' show gtkViewOf;
import 'place_fit.dart';
import 'place_system.dart';

// GTK 3 over dart:ffi: the symbols are the process's own, as the runner links GTK.

typedef _Ptr = Pointer<Void>;

final class _Rectangle extends Struct {
  @Int32()
  external int x;
  @Int32()
  external int y;
  @Int32()
  external int width;
  @Int32()
  external int height;
}

final _process = DynamicLibrary.process();
final _display = _process.lookupFunction<_Ptr Function(), _Ptr Function()>(
  'gdk_display_get_default',
);
final _isA = _process
    .lookupFunction<Int32 Function(_Ptr, IntPtr), int Function(_Ptr, int)>(
      'g_type_check_instance_is_a',
    );
final _toplevel = _process
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'gtk_widget_get_toplevel',
    );
final _mapped = _process
    .lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
      'gtk_widget_get_mapped',
    );
typedef _GetPair = Void Function(_Ptr, Pointer<Int32>, Pointer<Int32>);
typedef _GetPairDart = void Function(_Ptr, Pointer<Int32>, Pointer<Int32>);
final _position = _process.lookupFunction<_GetPair, _GetPairDart>(
  'gtk_window_get_position',
);
final _size = _process.lookupFunction<_GetPair, _GetPairDart>(
  'gtk_window_get_size',
);
typedef _SetPair = Void Function(_Ptr, Int32, Int32);
typedef _SetPairDart = void Function(_Ptr, int, int);
final _move = _process.lookupFunction<_SetPair, _SetPairDart>(
  'gtk_window_move',
);
final _resize = _process.lookupFunction<_SetPair, _SetPairDart>(
  'gtk_window_resize',
);
final _gdkWindow = _process
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'gtk_widget_get_window',
    );
final _frameExtents = _process
    .lookupFunction<
      Void Function(_Ptr, Pointer<_Rectangle>),
      void Function(_Ptr, Pointer<_Rectangle>)
    >('gdk_window_get_frame_extents');
final _windowWidth = _process
    .lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
      'gdk_window_get_width',
    );
final _windowHeight = _process
    .lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
      'gdk_window_get_height',
    );
final _monitorCount = _process
    .lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
      'gdk_display_get_n_monitors',
    );
final _monitor = _process
    .lookupFunction<_Ptr Function(_Ptr, Int32), _Ptr Function(_Ptr, int)>(
      'gdk_display_get_monitor',
    );
final _primaryMonitor = _process
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'gdk_display_get_primary_monitor',
    );
final _isActive = _process
    .lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
      'gtk_window_is_active',
    );
final _workArea = _process
    .lookupFunction<
      Void Function(_Ptr, Pointer<_Rectangle>),
      void Function(_Ptr, Pointer<_Rectangle>)
    >('gdk_monitor_get_workarea');
final _malloc = _process
    .lookupFunction<_Ptr Function(IntPtr), _Ptr Function(int)>('g_malloc0');
final _free = _process.lookupFunction<Void Function(_Ptr), void Function(_Ptr)>(
  'g_free',
);

/// Whether GTK's windows are X11's.
bool get onX11 {
  const typeOf = 'gdk_x11_display_get_type';
  if (!_process.providesSymbol(typeOf)) return false;
  final display = _display();
  return display != nullptr &&
      _isA(
            display,
            _process.lookupFunction<IntPtr Function(), int Function()>(
              typeOf,
            )(),
          ) !=
          0;
}

/// Which of GDK's [monitors] is the display [id] of [displays], the engine's; null where it cannot be told. The engine numbers a
/// monitor as it first sees it, but says them all in GDK's order each time one comes or goes, and [displays] keeps that order.
@visibleForTesting
int? monitorOf(int id, Iterable<Display> displays, int monitors) {
  final ids = [for (final it in displays) it.id];
  final at = ids.indexOf(id);
  return at < 0 || ids.length != monitors ? null : at;
}

/// The places of X11, in GTK's units: logical pixels, the same on every display.
final class X11Places implements PlaceSystem {
  _Ptr _windowOf(int view) {
    final widget = gtkViewOf(view);
    return widget == 0 ? nullptr : _toplevel(Pointer.fromAddress(widget));
  }

  // GTK keeps what it was told for the time the window is shown.
  @override
  bool get showsPlain => false;

  @override
  bool shown(int view) {
    final window = _windowOf(view);
    return window != nullptr && _mapped(window) != 0;
  }

  // What the window manager draws around the window, its title bar above all: GTK's own size and resizing leave it out.
  // Nothing before the window is on the screen; a title bar GTK draws itself is inside its window and is not found here.
  Size _around(_Ptr window) {
    if (_mapped(window) == 0) return Size.zero;
    final inside = _gdkWindow(window);
    final memory = _malloc(sizeOf<_Rectangle>()).cast<_Rectangle>();
    try {
      _frameExtents(inside, memory);
      return Size(
        math.max(0, memory.ref.width - _windowWidth(inside)).toDouble(),
        math.max(0, memory.ref.height - _windowHeight(inside)).toDouble(),
      );
    } finally {
      _free(memory.cast());
    }
  }

  // The window manager decides where a window is as it is shown: before that there is nothing to tell.
  @override
  WorkArea? frameOf(int view) {
    final window = _windowOf(view);
    if (window == nullptr || _mapped(window) == 0) return null;
    final numbers = _malloc(16).cast<Int32>();
    try {
      _position(window, numbers, numbers + 1);
      _size(window, numbers + 2, numbers + 3);
      final around = _around(window);
      return (
        area: Rect.fromLTWH(
          numbers[0].toDouble(),
          numbers[1].toDouble(),
          numbers[2] + around.width,
          numbers[3] + around.height,
        ),
        scale: 1,
      );
    } finally {
      _free(numbers.cast());
    }
  }

  @override
  void place(int view, Rect frame) {
    final window = _windowOf(view);
    if (window == nullptr) return;
    final around = _around(window);
    _move(window, frame.left.round(), frame.top.round());
    _resize(
      window,
      math.max(1, (frame.width - around.width).round()),
      math.max(1, (frame.height - around.height).round()),
    );
  }

  @override
  bool isActive(int view) {
    final window = _windowOf(view);
    return window != nullptr && _isActive(window) != 0;
  }

  @override
  List<WorkArea> get areas {
    final display = _display();
    final primary = _primaryMonitor(display);
    final areas = <WorkArea>[];
    _eachMonitor(display, (monitor, _, memory) {
      _workArea(monitor, memory);
      areas.insert(monitor == primary ? 0 : areas.length, _areaIn(memory));
    });
    return areas;
  }

  @override
  WorkArea? areaOf(Display display) {
    final gdk = _display();
    final at = monitorOf(
      display.id,
      PlatformDispatcher.instance.displays,
      _monitorCount(gdk),
    );
    if (at == null) return null;
    WorkArea? found;
    _eachMonitor(gdk, (monitor, number, memory) {
      if (number != at) return;
      _workArea(monitor, memory);
      found = _areaIn(memory);
    });
    return found;
  }

  WorkArea _areaIn(Pointer<_Rectangle> memory) {
    final area = memory.ref;
    return (
      area: Rect.fromLTWH(
        area.x.toDouble(),
        area.y.toDouble(),
        area.width.toDouble(),
        area.height.toDouble(),
      ),
      scale: 1,
    );
  }

  void _eachMonitor(
    _Ptr display,
    void Function(_Ptr monitor, int at, Pointer<_Rectangle> memory) each,
  ) {
    final memory = _malloc(sizeOf<_Rectangle>()).cast<_Rectangle>();
    try {
      for (var at = 0; at < _monitorCount(display); at++) {
        each(_monitor(display, at), at, memory);
      }
    } finally {
      _free(memory.cast());
    }
  }
}
