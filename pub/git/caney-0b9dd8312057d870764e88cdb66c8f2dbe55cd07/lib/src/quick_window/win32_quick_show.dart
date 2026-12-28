import 'dart:ffi' hide Size;
import 'dart:ui' show Offset, Size;

import '../files/win32_files.dart' show topLevelWindowOf;
import '../win32_memory.dart';
import '../windows/main_show.dart' show soon;
import '../windows/seam.dart' show QuickView;
import '../windows/session_lock.dart';
import '../windows/win32_main_show.dart';
import '../windows/win32_places.dart';
import 'quick_show.dart';

typedef _Handle = Pointer<Void>;

final _user32 = DynamicLibrary.open('user32.dll');
final _getLong = _user32
    .lookupFunction<
      IntPtr Function(_Handle, Int32),
      int Function(_Handle, int)
    >('GetWindowLongPtrW');
final _setLong = _user32
    .lookupFunction<
      IntPtr Function(_Handle, Int32, IntPtr),
      int Function(_Handle, int, int)
    >('SetWindowLongPtrW');
final _setWindowPos = _user32
    .lookupFunction<
      Int32 Function(_Handle, _Handle, Int32, Int32, Int32, Int32, Uint32),
      int Function(_Handle, _Handle, int, int, int, int, int)
    >('SetWindowPos');
final _foreground = _user32
    .lookupFunction<_Handle Function(), _Handle Function()>(
      'GetForegroundWindow',
    );
final _setForeground = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'SetForegroundWindow',
    );
final _isWindow = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>('IsWindow');
final _cursor = _user32
    .lookupFunction<
      Int32 Function(Pointer<Int32>),
      int Function(Pointer<Int32>)
    >('GetCursorPos');
final _setAttribute = DynamicLibrary.open('dwmapi.dll')
    .lookupFunction<
      Int32 Function(_Handle, Uint32, Pointer<Int32>, Uint32),
      int Function(_Handle, int, Pointer<Int32>, int)
    >('DwmSetWindowAttribute');

const _style = -16, _moreStyle = -20;
// WS_POPUP and WS_CLIPCHILDREN: no title, no border.
const _popup = 0x80000000 | 0x02000000;
// WS_EX_TOPMOST and WS_EX_TOOLWINDOW: over the others, and neither in the taskbar nor among the windows of Alt+Tab.
const _overAndUnlisted = 0x8 | 0x80, _listed = 0x40000;

/// A pop-up window of Win32, over the others.
final class Win32QuickShow implements QuickShow {
  final _show = Win32MainShow();
  final _places = Win32Places();
  _Handle _before = nullptr;

  @override
  bool get hiddenCounts => true;

  @override
  bool get locked => WindowsSessionLock().locked;

  static _Handle _windowOf(QuickView view) =>
      Pointer.fromAddress(topLevelWindowOf(view.view));

  @override
  void prepare(QuickView view) {
    final window = _windowOf(view);
    if (window == nullptr) return;
    _show.holdBack(view.view);
    _setLong(window, _style, _popup);
    _setLong(
      window,
      _moreStyle,
      _getLong(window, _moreStyle) & ~_listed | _overAndUnlisted,
    );
    // HWND_TOPMOST, with SWP_NOSIZE, SWP_NOMOVE, SWP_NOACTIVATE and SWP_FRAMECHANGED.
    _setWindowPos(window, Pointer.fromAddress(-1), 0, 0, 0, 0, 0x33);
    // DWMWA_WINDOW_CORNER_PREFERENCE: round. Windows 10 has none and refuses it.
    withFixed(4, (memory) {
      final round = memory.cast<Int32>()..value = 2;
      _setAttribute(window, 33, round, 4);
    });
  }

  void _place(QuickView view, Size size) {
    final pointer = withFixed(8, (memory) {
      final at = memory.cast<Int32>();
      return _cursor(at) == 0
          ? Offset.zero
          : Offset(at[0].toDouble(), at[1].toDouble());
    });
    final frame = quickFrame(pointer, size, _places.areas);
    // Another display's scale has Flutter's engine give the window another size once it is there.
    _places
      ..place(view.view, frame)
      ..place(view.view, frame);
  }

  @override
  Future<bool> open(QuickView view, Size size, String? token) async {
    final window = _windowOf(view);
    if (window == nullptr) return false;
    final before = _foreground();
    if (before != window) _before = before;
    _place(view, size);
    return _show.raise(view.view, token);
  }

  @override
  void resize(QuickView view, Size size) {
    final frame = _places.frameOf(view.view);
    if (frame == null) return;
    // The display it is on, wherever the pointer is by now.
    final next = quickFrame(frame.area.center, size, _places.areas);
    _places.place(view.view, next);
  }

  @override
  Future<void> close(QuickView view, {required bool giveBack}) async {
    final window = _windowOf(view), before = _before;
    _before = nullptr;
    // Only the program in front may put another there, so this comes before the window goes.
    final gives = giveBack && _foreground() == window && _isWindow(before) != 0;
    if (gives) _setForeground(before);
    _show.hide(view.view);
    if (gives) await soon(() => _foreground() == before);
  }
}
