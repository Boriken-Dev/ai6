import 'dart:ffi';

import '../files/win32_files.dart' show topLevelWindowOf;
import 'main_show.dart';
import 'win32_procedure.dart';

typedef _Handle = Pointer<Void>;

// WINDOWPOS.
final class _WindowPosition extends Struct {
  external _Handle window;
  external _Handle after;
  @Int32()
  external int x;
  @Int32()
  external int y;
  @Int32()
  external int width;
  @Int32()
  external int height;
  @Uint32()
  external int flags;
}

final _user32 = DynamicLibrary.open('user32.dll');
final _showWindow = _user32
    .lookupFunction<Int32 Function(_Handle, Int32), int Function(_Handle, int)>(
      'ShowWindow',
    );
final _isIconic = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>('IsIconic');
final _isVisible = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'IsWindowVisible',
    );
final _setForeground = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'SetForegroundWindow',
    );
final _foreground = _user32
    .lookupFunction<_Handle Function(), _Handle Function()>(
      'GetForegroundWindow',
    );
const _hide = 0, _show = 5, _showMinimized = 7, _restore = 9;
const _wmShowWindow = 0x18, _wmPositionChanging = 0x46;
const _noZOrder = 0x4, _noActivate = 0x10, _showFlag = 0x40;

/// Takes the one show that Flutter's engine does at a window's first frame out of the messages, and calls [shown] after it. A hook cannot:
/// what it changes in the message is not read.
ProcedureBefore _holdBack(_Handle window, void Function() shown) {
  late final ProcedureBefore held;
  return held = ProcedureBefore(window, (message, wParam, lParam) {
    // Nor is Flutter told of a show that is not one, or it would think its window seen.
    if (message == _wmShowWindow && wParam != 0) return 0;
    if (message == _wmPositionChanging) {
      final position = Pointer<_WindowPosition>.fromAddress(lParam).ref;
      if (position.flags & _showFlag != 0) {
        position.flags = position.flags & ~_showFlag | _noActivate | _noZOrder;
        held.end();
        Future<void>(shown);
      }
    }
    return null;
  });
}

/// The window's own HWND, which Flutter's engine names.
final class Win32MainShow implements MainShow {
  ProcedureBefore? _held;

  // Whether it is minimised as its first frame comes: the engine's show would bring it back from there.
  bool _minimizedThen = false;

  // Whether it was on the screen and was hidden.
  bool _left = false;

  _Handle _windowOf(int view) => Pointer.fromAddress(topLevelWindowOf(view));

  @override
  void holdBack(int view) {
    final window = _windowOf(view);
    if (window == nullptr) return;
    _held = _holdBack(window, () {
      if (_minimizedThen) show(view, minimized: true);
    });
  }

  void _release() {
    _held?.end();
    _held = null;
    _minimizedThen = false;
  }

  @override
  void show(int view, {required bool minimized}) {
    final window = _windowOf(view);
    if (minimized && window != nullptr && _isUnseen(window)) {
      if (_held == null) holdBack(view);
      _minimizedThen = true;
      return;
    }
    _release();
    if (window == nullptr) return;
    _left = false;
    _showWindow(
      window,
      minimized
          ? _showMinimized
          : _isIconic(window) != 0
          ? _restore
          : _show,
    );
  }

  bool _isUnseen(_Handle window) =>
      _isVisible(window) == 0 && !_left && !(_held?.isDone ?? false);

  @override
  bool minimize(int view) {
    final window = _windowOf(view);
    if (window == nullptr || !_isUnseen(window)) return false;
    show(view, minimized: true);
    return true;
  }

  @override
  void hide(int view) {
    final window = _windowOf(view);
    if (window == nullptr) return;
    _minimizedThen = false;
    if (_isUnseen(window)) {
      if (_held == null) holdBack(view);
    } else {
      _left = true;
      _showWindow(window, _hide);
    }
  }

  @override
  Future<bool> raise(int view, String? token) async {
    show(view, minimized: false);
    final window = _windowOf(view);
    if (window == nullptr) return false;
    // Refused, it lights the window's button in the taskbar.
    _setForeground(window);
    return soon(() => _isVisible(window) != 0 && _foreground() == window);
  }

  @override
  void listen(void Function() wanted) {}

  // Its messages tell of it: `WM_SIZE` comes also for a minimise of the app's own, and for one of every window at once.
  @override
  bool isMinimizedByPerson(int view) => false;

  @override
  bool get unminimizesToHide => false;

  @override
  void dispose() => _release();
}
