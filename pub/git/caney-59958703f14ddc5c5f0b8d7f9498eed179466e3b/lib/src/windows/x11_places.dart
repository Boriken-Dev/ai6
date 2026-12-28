import 'dart:ffi';
import 'dart:ui' show Rect;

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
final _monitorCount = _process
    .lookupFunction<Int32 Function(_Ptr), int Function(_Ptr)>(
      'gdk_display_get_n_monitors',
    );
final _monitor = _process
    .lookupFunction<_Ptr Function(_Ptr, Int32), _Ptr Function(_Ptr, int)>(
      'gdk_display_get_monitor',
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

  // The window manager decides where a window is as it is shown: before that there is nothing to tell.
  @override
  WorkArea? frameOf(int view) {
    final window = _windowOf(view);
    if (window == nullptr || _mapped(window) == 0) return null;
    final numbers = _malloc(16).cast<Int32>();
    try {
      _position(window, numbers, numbers + 1);
      _size(window, numbers + 2, numbers + 3);
      return (
        area: Rect.fromLTWH(
          numbers[0].toDouble(),
          numbers[1].toDouble(),
          numbers[2].toDouble(),
          numbers[3].toDouble(),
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
    _move(window, frame.left.round(), frame.top.round());
    _resize(window, frame.width.round(), frame.height.round());
  }

  @override
  List<WorkArea> get areas {
    final display = _display();
    final memory = _malloc(sizeOf<_Rectangle>()).cast<_Rectangle>();
    try {
      return [
        for (var at = 0; at < _monitorCount(display); at++)
          () {
            _workArea(_monitor(display, at), memory);
            final area = memory.ref;
            return (
              area: Rect.fromLTWH(
                area.x.toDouble(),
                area.y.toDouble(),
                area.width.toDouble(),
                area.height.toDouble(),
              ),
              scale: 1.0,
            );
          }(),
      ];
    } finally {
      _free(memory.cast());
    }
  }
}
