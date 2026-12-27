import 'dart:ffi';
import 'dart:ui' show Rect;

import '../files/win32_files.dart' show topLevelWindowOf;
import 'place_fit.dart';
import 'place_system.dart';

typedef _Handle = Pointer<Void>;

final class _Rect extends Struct {
  @Int32()
  external int left;
  @Int32()
  external int top;
  @Int32()
  external int right;
  @Int32()
  external int bottom;

  Rect get rect => Rect.fromLTRB(
    left.toDouble(),
    top.toDouble(),
    right.toDouble(),
    bottom.toDouble(),
  );
}

final class _MonitorInfo extends Struct {
  @Uint32()
  external int size;
  external _Rect monitor;
  external _Rect work;
  @Uint32()
  external int flags;
}

final _user32 = DynamicLibrary.open('user32.dll');
final _ole32 = DynamicLibrary.open('ole32.dll');
final _alloc = _ole32
    .lookupFunction<_Handle Function(IntPtr), _Handle Function(int)>(
      'CoTaskMemAlloc',
    );
final _free = _ole32
    .lookupFunction<Void Function(_Handle), void Function(_Handle)>(
      'CoTaskMemFree',
    );
final _windowRect = _user32
    .lookupFunction<
      Int32 Function(_Handle, Pointer<_Rect>),
      int Function(_Handle, Pointer<_Rect>)
    >('GetWindowRect');
final _setWindowPos = _user32
    .lookupFunction<
      Int32 Function(_Handle, _Handle, Int32, Int32, Int32, Int32, Uint32),
      int Function(_Handle, _Handle, int, int, int, int, int)
    >('SetWindowPos');
final _windowDpi = _user32
    .lookupFunction<Uint32 Function(_Handle), int Function(_Handle)>(
      'GetDpiForWindow',
    );
final _isVisible = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'IsWindowVisible',
    );
typedef _EachMonitor = Int32 Function(_Handle, _Handle, Pointer<_Rect>, IntPtr);
final _enumMonitors = _user32
    .lookupFunction<
      Int32 Function(
        _Handle,
        Pointer<_Rect>,
        Pointer<NativeFunction<_EachMonitor>>,
        IntPtr,
      ),
      int Function(
        _Handle,
        Pointer<_Rect>,
        Pointer<NativeFunction<_EachMonitor>>,
        int,
      )
    >('EnumDisplayMonitors');
final _monitorInfo = _user32
    .lookupFunction<
      Int32 Function(_Handle, Pointer<_MonitorInfo>),
      int Function(_Handle, Pointer<_MonitorInfo>)
    >('GetMonitorInfoW');
final _monitorDpi = DynamicLibrary.open('shcore.dll')
    .lookupFunction<
      Int32 Function(_Handle, Int32, Pointer<Uint32>, Pointer<Uint32>),
      int Function(_Handle, int, Pointer<Uint32>, Pointer<Uint32>)
    >('GetDpiForMonitor');

// SWP_NOZORDER and SWP_NOACTIVATE.
const _quietly = 0x0004 | 0x0010;

T _with<T>(int bytes, T Function(_Handle memory) use) {
  final memory = _alloc(bytes);
  if (memory == nullptr) throw StateError('Out of memory.');
  try {
    return use(memory);
  } finally {
    _free(memory);
  }
}

/// Windows' own places, in physical pixels of the whole desktop.
final class Win32Places implements PlaceSystem {
  // Flutter shows a window at its first frame with SW_SHOWNORMAL.
  @override
  bool get showsPlain => true;

  @override
  WorkArea? frameOf(int view) {
    final window = topLevelWindowOf(view);
    if (window == 0) return null;
    final handle = Pointer<Void>.fromAddress(window);
    return _with(
      sizeOf<_Rect>(),
      (memory) => _windowRect(handle, memory.cast()) == 0
          ? null
          : (
              area: memory.cast<_Rect>().ref.rect,
              scale: _windowDpi(handle) / 96,
            ),
    );
  }

  @override
  void place(int view, Rect frame) {
    final window = topLevelWindowOf(view);
    if (window == 0) return;
    _setWindowPos(
      Pointer.fromAddress(window),
      nullptr,
      frame.left.round(),
      frame.top.round(),
      frame.width.round(),
      frame.height.round(),
      _quietly,
    );
  }

  @override
  bool shown(int view) {
    final window = topLevelWindowOf(view);
    return window != 0 && _isVisible(Pointer.fromAddress(window)) != 0;
  }

  @override
  List<WorkArea> get areas {
    final areas = <WorkArea>[];
    final each = NativeCallable<_EachMonitor>.isolateLocal((
      _Handle monitor,
      _Handle _,
      Pointer<_Rect> _,
      int _,
    ) {
      _with(sizeOf<_MonitorInfo>() + 8, (memory) {
        final info = memory.cast<_MonitorInfo>();
        info.ref.size = sizeOf<_MonitorInfo>();
        if (_monitorInfo(monitor, info) == 0) return;
        final dpi = Pointer<Uint32>.fromAddress(
          memory.address + sizeOf<_MonitorInfo>(),
        );
        // The DPI a window there has (MDT_EFFECTIVE_DPI).
        final known = _monitorDpi(monitor, 0, dpi, dpi + 1) == 0;
        areas.add((
          area: info.ref.work.rect,
          scale: known ? dpi.value / 96 : 1,
        ));
      });
      return 1;
    }, exceptionalReturn: 1);
    try {
      _enumMonitors(nullptr, nullptr, each.nativeFunction, 0);
    } finally {
      each.close();
    }
    return areas;
  }
}
