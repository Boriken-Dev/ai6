import 'dart:ffi';
import 'dart:ui' as ui;

import '../files/linux_gtk.dart' show gtkViewOf;
import 'pointer_lock.dart';
import 'pointer_picture.dart';
import 'recentred_pointer.dart';
import 'system_keys.dart';
import 'unavailable.dart';
import 'wayland_input.dart';

// GDK 3 over dart:ffi: the symbols are the process's own, as the runner links GTK.

typedef _Ptr = Pointer<Void>;

final _process = DynamicLibrary.process();

final _displayDefault = _process
    .lookupFunction<_Ptr Function(), _Ptr Function()>(
      'gdk_display_get_default',
    );
final _isA = _process
    .lookupFunction<Int32 Function(_Ptr, IntPtr), int Function(_Ptr, int)>(
      'g_type_check_instance_is_a',
    );
final _defaultSeat = _process
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'gdk_display_get_default_seat',
    );
final _seatPointer = _process
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'gdk_seat_get_pointer',
    );
final _toplevel = _process
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'gtk_widget_get_toplevel',
    );
final _windowOfWidget = _process
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'gtk_widget_get_window',
    );
final _isActive = _process
    .lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
      'gtk_window_is_active',
    );
final _scaleFactor = _process
    .lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
      'gtk_widget_get_scale_factor',
    );
final _translate = _process
    .lookupFunction<
      Int32 Function(_Ptr, _Ptr, Int32, Int32, Pointer<Int32>, Pointer<Int32>),
      int Function(_Ptr, _Ptr, int, int, Pointer<Int32>, Pointer<Int32>)
    >('gtk_widget_translate_coordinates');
final _origin = _process
    .lookupFunction<
      Int32 Function(_Ptr, Pointer<Int32>, Pointer<Int32>),
      int Function(_Ptr, Pointer<Int32>, Pointer<Int32>)
    >('gdk_window_get_origin');
final _devicePosition = _process
    .lookupFunction<
      Void Function(_Ptr, _Ptr, Pointer<Int32>, Pointer<Int32>),
      void Function(_Ptr, _Ptr, Pointer<Int32>, Pointer<Int32>)
    >('gdk_device_get_position');
final _deviceWarp = _process
    .lookupFunction<
      Void Function(_Ptr, _Ptr, Int32, Int32),
      void Function(_Ptr, _Ptr, int, int)
    >('gdk_device_warp');
final _defaultScreen = _process
    .lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'gdk_display_get_default_screen',
    );
final _setCursor = _process
    .lookupFunction<Void Function(_Ptr, _Ptr), void Function(_Ptr, _Ptr)>(
      'gdk_window_set_cursor',
    );
final _cursorOfSurface = _process
    .lookupFunction<
      _Ptr Function(_Ptr, _Ptr, Double, Double),
      _Ptr Function(_Ptr, _Ptr, double, double)
    >('gdk_cursor_new_from_surface');
final _imageSurface = _process
    .lookupFunction<
      _Ptr Function(Int32, Int32, Int32),
      _Ptr Function(int, int, int)
    >('cairo_image_surface_create');
final _surfaceData = _process
    .lookupFunction<
      Pointer<Uint8> Function(_Ptr),
      Pointer<Uint8> Function(_Ptr)
    >('cairo_image_surface_get_data');
final _surfaceStride = _process
    .lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
      'cairo_image_surface_get_stride',
    );
final _surfaceDirty = _process
    .lookupFunction<Void Function(_Ptr), void Function(_Ptr)>(
      'cairo_surface_mark_dirty',
    );
final _surfaceScale = _process
    .lookupFunction<
      Void Function(_Ptr, Double, Double),
      void Function(_Ptr, double, double)
    >('cairo_surface_set_device_scale');
final _surfaceDestroy = _process
    .lookupFunction<Void Function(_Ptr), void Function(_Ptr)>(
      'cairo_surface_destroy',
    );
final _unref = _process
    .lookupFunction<Void Function(_Ptr), void Function(_Ptr)>('g_object_unref');
final _gMalloc = _process
    .lookupFunction<_Ptr Function(IntPtr), _Ptr Function(int)>('g_malloc0');
final _gFree = _process
    .lookupFunction<Void Function(_Ptr), void Function(_Ptr)>('g_free');

// Whether GDK's display is of the kind whose type [typeOf] gives; a GDK built without that kind has no such function.
bool _displayIs(String typeOf) {
  if (!_process.providesSymbol(typeOf)) return false;
  final display = _displayDefault();
  final type = _process.lookupFunction<IntPtr Function(), int Function()>(
    typeOf,
  )();
  return display != nullptr && _isA(display, type) != 0;
}

final _wayland = _displayIs('gdk_wayland_display_get_type')
    ? WaylandInput(_WaylandWindows())
    : null;

/// On X11 a program that takes the window manager's keys has the whole keyboard (`XGrabKeyboard`) until it lets go, hung or not, and
/// nothing outside it can end that: so they are not taken there.
KeyHold createLinuxKeys() {
  final wayland = _wayland;
  return wayland == null || !wayland.hasKeys ? NoKeys() : WaylandKeys(wayland);
}

PointerHold createLinuxPointer() {
  final wayland = _wayland;
  if (wayland != null) {
    return wayland.hasPointer ? WaylandPointer(wayland) : NoPointer();
  }
  return _displayIs('gdk_x11_display_get_type')
      ? RecentredPointer(GdkPointerCalls())
      : NoPointer();
}

/// The top-level window the view [viewId] is in, or null.
_Ptr? _toplevelOf(int viewId) {
  final view = gtkViewOf(viewId);
  if (view == 0) return null;
  final top = _toplevel(_Ptr.fromAddress(view));
  return top == nullptr || _windowOfWidget(top) == nullptr ? null : top;
}

final class _WaylandWindows implements WaylandWindows {
  @override
  _Ptr get display =>
      _process.lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
        'gdk_wayland_display_get_wl_display',
      )(_displayDefault());

  @override
  _Ptr get seat =>
      _process.lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
        'gdk_wayland_seat_get_wl_seat',
      )(_defaultSeat(_displayDefault()));

  @override
  _Ptr get pointer =>
      _process.lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
        'gdk_wayland_device_get_wl_pointer',
      )(_seatPointer(_defaultSeat(_displayDefault())));

  @override
  bool isActive(int viewId) {
    final top = _toplevelOf(viewId);
    return top != null && _isActive(top) != 0;
  }

  @override
  _Ptr surfaceOf(int viewId) {
    final top = _toplevelOf(viewId);
    if (top == null) return nullptr;
    return _process.lookupFunction<_Ptr Function(_Ptr), _Ptr Function(_Ptr)>(
      'gdk_wayland_window_get_wl_surface',
    )(_windowOfWidget(top));
  }
}

T _withInts<T>(T Function(Pointer<Int32> x, Pointer<Int32> y) use) {
  final memory = _gMalloc(8).cast<Int32>();
  try {
    return use(memory, memory + 1);
  } finally {
    _gFree(memory.cast());
  }
}

/// The pointer of an X11 display through GDK, in its logical pixels of the screen.
final class GdkPointerCalls implements PointerCalls {
  _Ptr get _pointer => _seatPointer(_defaultSeat(_displayDefault()));

  @override
  bool get available => true;

  @override
  bool inFront(int viewId) {
    final top = _toplevelOf(viewId);
    return top != null && _isActive(top) != 0;
  }

  @override
  (int, int)? position() => _withInts((x, y) {
    _devicePosition(_pointer, nullptr, x, y);
    return (x.value, y.value);
  });

  @override
  void place(int x, int y) =>
      _deviceWarp(_pointer, _defaultScreen(_displayDefault()), x, y);

  @override
  ({int x, int y, double scale})? placeOf(int viewId, ui.Offset point) {
    final top = _toplevelOf(viewId);
    if (top == null) return null;
    return _withInts((x, y) {
      final view = _Ptr.fromAddress(gtkViewOf(viewId));
      if (_translate(view, top, point.dx.round(), point.dy.round(), x, y) ==
          0) {
        return null;
      }
      final (left, topmost) = (x.value, y.value);
      _origin(_windowOfWidget(top), x, y);
      return (x: x.value + left, y: y.value + topmost, scale: 1);
    });
  }
}

/// The pointer's pictures as GDK cursors of the view's top-level window, where the engine sets its own.
final class GdkPictureCalls implements PictureCalls {
  @override
  double? scaleOf(int viewId) {
    final top = _toplevelOf(viewId);
    return top == null ? null : _scaleFactor(top).toDouble();
  }

  @override
  Object? make(PointerPicture picture, double scale) {
    final (width, height, rgba) = picture.at(scale);
    final surface = _imageSurface(0, width, height);
    try {
      final data = _surfaceData(surface);
      if (data == nullptr) return null;
      final stride = _surfaceStride(surface);
      final bytes = data.asTypedList(stride * height);
      final colours = premultiplied(rgba);
      for (var y = 0; y < height; y++) {
        for (var x = 0; x < width; x++) {
          final from = (y * width + x) * 4;
          final to = y * stride + x * 4;
          bytes[to] = colours[from + 2];
          bytes[to + 1] = colours[from + 1];
          bytes[to + 2] = colours[from];
          bytes[to + 3] = colours[from + 3];
        }
      }
      _surfaceDirty(surface);
      _surfaceScale(surface, scale, scale);
      final size = ui.Size(width / scale, height / scale);
      final hot = picture.hotSpot / picture.scale;
      final cursor = _cursorOfSurface(
        _displayDefault(),
        surface,
        hot.dx.clamp(0, size.width - 1 / scale),
        hot.dy.clamp(0, size.height - 1 / scale),
      );
      return cursor == nullptr ? null : cursor;
    } finally {
      _surfaceDestroy(surface);
    }
  }

  @override
  void show(Object pointer, int viewId) {
    final top = _toplevelOf(viewId);
    if (top != null) _setCursor(_windowOfWidget(top), pointer as _Ptr);
  }

  @override
  void free(Object pointer) => _unref(pointer as _Ptr);
}
