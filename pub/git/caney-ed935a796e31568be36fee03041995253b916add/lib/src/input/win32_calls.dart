import 'dart:ffi';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'pointer_picture.dart';
import 'recentred_pointer.dart';
import 'win32_keys.dart';

final _user32 = DynamicLibrary.open('user32.dll');
final _kernel32 = DynamicLibrary.open('kernel32.dll');
final _gdi32 = DynamicLibrary.open('gdi32.dll');
final _ole32 = DynamicLibrary.open('ole32.dll');

typedef _Handle = Pointer<Void>;

final class _Point extends Struct {
  @Int32()
  external int x;
  @Int32()
  external int y;
}

// KBDLLHOOKSTRUCT.
final class _Key extends Struct {
  @Uint32()
  external int key;
  @Uint32()
  external int scan;
  @Uint32()
  external int flags;
  @Uint32()
  external int time;
  @UintPtr()
  external int extra;
}

// ICONINFO.
final class _IconInfo extends Struct {
  @Int32()
  external int isIcon;
  @Uint32()
  external int x;
  @Uint32()
  external int y;
  external _Handle mask;
  external _Handle colour;
}

final _alloc = _ole32
    .lookupFunction<_Handle Function(IntPtr), _Handle Function(int)>(
      'CoTaskMemAlloc',
    );
final _free = _ole32
    .lookupFunction<Void Function(_Handle), void Function(_Handle)>(
      'CoTaskMemFree',
    );
final _currentThread = _kernel32
    .lookupFunction<Uint32 Function(), int Function()>('GetCurrentThreadId');
final _module = _kernel32
    .lookupFunction<
      _Handle Function(Pointer<Uint16>),
      _Handle Function(Pointer<Uint16>)
    >('GetModuleHandleW');
final _ticks = _kernel32.lookupFunction<Uint64 Function(), int Function()>(
  'GetTickCount64',
);
final _windowThread = _user32
    .lookupFunction<
      Uint32 Function(_Handle, _Handle),
      int Function(_Handle, _Handle)
    >('GetWindowThreadProcessId');
final _foreground = _user32
    .lookupFunction<_Handle Function(), _Handle Function()>(
      'GetForegroundWindow',
    );
final _keyState = _user32
    .lookupFunction<Int16 Function(Int32), int Function(int)>(
      'GetAsyncKeyState',
    );
typedef _HookN = IntPtr Function(Int32, UintPtr, Pointer<_Key>);
final _setHook = _user32
    .lookupFunction<
      _Handle Function(Int32, Pointer<NativeFunction<_HookN>>, _Handle, Uint32),
      _Handle Function(int, Pointer<NativeFunction<_HookN>>, _Handle, int)
    >('SetWindowsHookExW');
final _nextHook = _user32
    .lookupFunction<
      IntPtr Function(_Handle, Int32, UintPtr, Pointer<_Key>),
      int Function(_Handle, int, int, Pointer<_Key>)
    >('CallNextHookEx');
final _unhook = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'UnhookWindowsHookEx',
    );
final _cursorPos = _user32
    .lookupFunction<
      Int32 Function(Pointer<_Point>),
      int Function(Pointer<_Point>)
    >('GetCursorPos');
final _setCursorPos = _user32
    .lookupFunction<Int32 Function(Int32, Int32), int Function(int, int)>(
      'SetCursorPos',
    );
final _clientToScreen = _user32
    .lookupFunction<
      Int32 Function(_Handle, Pointer<_Point>),
      int Function(_Handle, Pointer<_Point>)
    >('ClientToScreen');
final _findWindowEx = _user32
    .lookupFunction<
      _Handle Function(_Handle, _Handle, Pointer<Uint16>, _Handle),
      _Handle Function(_Handle, _Handle, Pointer<Uint16>, _Handle)
    >('FindWindowExW');
final _dpiOf = _user32
    .lookupFunction<Uint32 Function(_Handle), int Function(_Handle)>(
      'GetDpiForWindow',
    );
final _setCursor = _user32
    .lookupFunction<_Handle Function(_Handle), _Handle Function(_Handle)>(
      'SetCursor',
    );
final _createIcon = _user32
    .lookupFunction<
      _Handle Function(Pointer<_IconInfo>),
      _Handle Function(Pointer<_IconInfo>)
    >('CreateIconIndirect');
final _destroyCursor = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'DestroyCursor',
    );
final _createBitmap = _gdi32
    .lookupFunction<
      _Handle Function(Int32, Int32, Uint32, Uint32, Pointer<Uint8>),
      _Handle Function(int, int, int, int, Pointer<Uint8>)
    >('CreateBitmap');
final _deleteObject = _gdi32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'DeleteObject',
    );

// Run with the hook or the cursor when the isolate ends (a hot restart). Each returns a BOOL where a finalizer returns nothing: the
// value is left in a register and never read.
final _unhookAtEnd = NativeFinalizer(
  _user32.lookup<NativeFinalizerFunction>('UnhookWindowsHookEx'),
);
final _destroyAtEnd = NativeFinalizer(
  _user32.lookup<NativeFinalizerFunction>('DestroyCursor'),
);

// The engine's own export that Flutter's windowing uses. Absent in a test host or another embedder.
final _Handle Function(int, int)? _topLevelOf = () {
  try {
    return DynamicLibrary.open('flutter_windows.dll').lookupFunction<
      _Handle Function(Int64, Int64),
      _Handle Function(int, int)
    >('InternalFlutterWindows_WindowManager_GetTopLevelWindowHandle');
  } on ArgumentError {
    return null;
  }
}();

/// The top-level window of the view [viewId] when this thread is its own; null otherwise.
_Handle? _windowOf(int viewId) {
  final engine = ui.PlatformDispatcher.instance.engineId;
  if (engine == null) return null;
  final window = _topLevelOf?.call(engine, viewId);
  if (window == null || window == nullptr) return null;
  return _windowThread(window, nullptr) == _currentThread() ? window : null;
}

T _withMemory<T>(int bytes, T Function(_Handle memory) use) {
  final memory = _alloc(bytes);
  if (memory == nullptr) throw StateError('Out of memory.');
  try {
    memory.cast<Uint8>().asTypedList(bytes).fillRange(0, bytes, 0);
    return use(memory);
  } finally {
    _free(memory);
  }
}

/// The keyboard's calls over `dart:ffi`.
final class Win32KeyboardCalls implements KeyboardCalls, Finalizable {
  static const _lowLevelKeyboard = 13;
  static const _keyUp = 0x0101, _sysKeyUp = 0x0105;

  _Handle _hook = nullptr;
  late bool Function(int key, {required bool down}) _onKey;
  // Kept for the isolate's life: never closed under a call.
  late final _call = NativeCallable<_HookN>.isolateLocal(
    _called,
    exceptionalReturn: 0,
  );

  int _called(int code, int message, Pointer<_Key> key) {
    if (code == 0 &&
        _onKey(key.ref.key, down: message != _keyUp && message != _sysKeyUp)) {
      return 1;
    }
    return _nextHook(nullptr, code, message, key);
  }

  @override
  int windowOf(int viewId) => _windowOf(viewId)?.address ?? 0;

  @override
  bool hook(bool Function(int key, {required bool down}) onKey) {
    _onKey = onKey;
    // A hook of the whole session names a module, though Windows loads none for this kind.
    final module = _module(nullptr);
    _hook = _setHook(_lowLevelKeyboard, _call.nativeFunction, module, 0);
    if (_hook == nullptr) return false;
    _unhookAtEnd.attach(this, _hook, detach: this);
    return true;
  }

  @override
  void unhook() {
    if (_hook == nullptr) return;
    _unhookAtEnd.detach(this);
    _unhook(_hook);
    _hook = nullptr;
  }

  @override
  int foreground() => _foreground().address;

  @override
  bool isDown(int key) => _keyState(key) < 0;

  @override
  int now() => _ticks();
}

/// The pointer's calls over `dart:ffi`, in physical pixels of the screen.
final class Win32PointerCalls implements PointerCalls {
  @override
  bool get available => true;

  @override
  bool inFront(int viewId) => _windowOf(viewId) == _foreground();

  @override
  (int, int)? position() => _withMemory(sizeOf<_Point>(), (memory) {
    final at = memory.cast<_Point>();
    return _cursorPos(at) == 0 ? null : (at.ref.x, at.ref.y);
  });

  @override
  void place(int x, int y) => _setCursorPos(x, y);

  @override
  ({int x, int y, double scale})? placeOf(int viewId, ui.Offset point) {
    final window = _windowOf(viewId);
    if (window == null) return null;
    const name = 'FLUTTERVIEW';
    return _withMemory((name.length + 1) * 2, (memory) {
      memory.cast<Uint16>().asTypedList(name.length).setAll(0, name.codeUnits);
      final view = _findWindowEx(window, nullptr, memory.cast(), nullptr);
      if (view == nullptr) return null;
      final scale = _dpiOf(view) / 96;
      final at = memory.cast<_Point>();
      at.ref
        ..x = (point.dx * scale).round()
        ..y = (point.dy * scale).round();
      _clientToScreen(view, at);
      return (x: at.ref.x, y: at.ref.y, scale: scale);
    });
  }
}

/// A cursor of Windows, destroyed with the isolate if not before.
final class Win32Cursor implements Finalizable {
  Win32Cursor._(this.handle) {
    _destroyAtEnd.attach(this, handle, detach: this);
  }

  final Pointer<Void> handle;
}

/// The pointer's pictures over `dart:ffi`. Not through the engine's `createCustomCursor/windows`: its `deleteCustomCursor` calls
/// `DeleteObject`, which frees no cursor, and a process has room for 10,000.
final class Win32PictureCalls implements PictureCalls {
  @override
  double? scaleOf(int viewId) {
    final window = _windowOf(viewId);
    return window == null ? null : _dpiOf(window) / 96;
  }

  @override
  Object? make(PointerPicture picture, double scale) {
    final (width, height, rgba) = picture.at(scale);
    final colours = Uint8List(rgba.length);
    // One bit a pixel in rows of 16, set where the screen shows: Windows reads it in a picture with no alpha at all.
    final row = (width + 15) ~/ 16 * 2;
    final mask = Uint8List(row * height);
    for (var at = 0; at < rgba.length; at += 4) {
      if (rgba[at + 3] == 0) {
        final pixel = at ~/ 4;
        final x = pixel % width;
        mask[pixel ~/ width * row + x ~/ 8] |= 0x80 >> (x % 8);
        continue;
      }
      colours[at] = rgba[at + 2];
      colours[at + 1] = rgba[at + 1];
      colours[at + 2] = rgba[at];
      colours[at + 3] = rgba[at + 3];
    }
    final colour = _bitmap(width, height, 32, colours);
    final cut = _bitmap(width, height, 1, mask);
    try {
      return _withMemory(sizeOf<_IconInfo>(), (memory) {
        final info = memory.cast<_IconInfo>();
        final by = width / picture.width;
        info.ref
          ..isIcon = 0
          ..x = (picture.hotSpot.dx * by).round().clamp(0, width - 1)
          ..y = (picture.hotSpot.dy * by).round().clamp(0, height - 1)
          ..mask = cut
          ..colour = colour;
        final cursor = _createIcon(info);
        return cursor == nullptr ? null : Win32Cursor._(cursor);
      });
    } finally {
      _deleteObject(colour);
      _deleteObject(cut);
    }
  }

  _Handle _bitmap(int width, int height, int bits, Uint8List bytes) =>
      _withMemory(bytes.length, (memory) {
        final data = memory.cast<Uint8>();
        data.asTypedList(bytes.length).setAll(0, bytes);
        return _createBitmap(width, height, 1, bits, data);
      });

  @override
  void show(Object pointer, int viewId) =>
      _setCursor((pointer as Win32Cursor).handle);

  @override
  void free(Object pointer) {
    _destroyAtEnd.detach(pointer);
    _destroyCursor((pointer as Win32Cursor).handle);
  }
}
