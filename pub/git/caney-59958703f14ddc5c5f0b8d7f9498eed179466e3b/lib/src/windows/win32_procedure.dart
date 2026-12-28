import 'dart:ffi';

typedef _Handle = Pointer<Void>;
typedef _Procedure = IntPtr Function(_Handle, Uint32, UintPtr, IntPtr);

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
final _callProcedure = _user32
    .lookupFunction<
      IntPtr Function(_Handle, _Handle, Uint32, UintPtr, IntPtr),
      int Function(_Handle, _Handle, int, int, int)
    >('CallWindowProcW');

const _windowProcedure = -4;

/// Hears the messages of [window], one of this thread's, before its own procedure does. What [heard] answers is the answer, and null lets the
/// message through.
final class ProcedureBefore {
  ProcedureBefore(this.window, this.heard) {
    _before = _setLong(
      window,
      _windowProcedure,
      _procedure.nativeFunction.address,
    );
  }

  final Pointer<Void> window;
  final int? Function(int message, int wParam, int lParam) heard;
  late final int _before;
  late final _procedure = NativeCallable<_Procedure>.isolateLocal(
    _heard,
    exceptionalReturn: 0,
  );
  bool _done = false;

  bool get isDone => _done;

  int _heard(_Handle window, int message, int wParam, int lParam) =>
      (_done ? null : heard(message, wParam, lParam)) ??
      _callProcedure(
        Pointer.fromAddress(_before),
        window,
        message,
        wParam,
        lParam,
      );

  /// Gives the window its own procedure again.
  void end() {
    if (_done) return;
    _done = true;
    // Another that came after this one goes on calling it.
    if (_getLong(window, _windowProcedure) !=
        _procedure.nativeFunction.address) {
      return;
    }
    _setLong(window, _windowProcedure, _before);
    // Not under its own call.
    Future<void>(_procedure.close);
  }
}

const _wmClose = 0x10, _wmSize = 0x05, _wmSysCommand = 0x112;
const _scMinimize = 0xF020, _sizeMinimized = 1;
const _down = 0x28, _leftWindows = 0x5B, _rightWindows = 0x5C;

final _keyState = _user32
    .lookupFunction<Int16 Function(Int32), int Function(int)>(
      'GetAsyncKeyState',
    );

/// Whether the Down arrow and a Windows key are held now.
bool winAndDownHeld() =>
    _keyState(_down) < 0 &&
    (_keyState(_leftWindows) < 0 || _keyState(_rightWindows) < 0);

/// Calls [closing] at each request to close [window], and nobody after it hears the request. Flutter's engine makes one to the only window of the
/// process a request to end the app, and tells the window's delegate nothing; it counts hidden windows and those that Windows or a driver
/// made, so which one it does differs from computer to computer.
///
/// While [heeds] says so, calls [minimized] after each minimise of the window that a `WM_SYSCOMMAND` of `SC_MINIMIZE` asks
/// for, or that comes while Win and Down are held. One by `ShowWindow` with neither is let be, as the program's own.
ProcedureBefore takeCloses(
  Pointer<Void> window,
  void Function() closing, {
  bool Function()? heeds,
  void Function()? minimized,
  bool Function() winAndDown = winAndDownHeld,
}) {
  var asked = false;
  late final ProcedureBefore hearing;
  return hearing = ProcedureBefore(window, (message, wParam, _) {
    if (message == _wmClose) {
      closing();
      return 0;
    }
    if (minimized == null || !(heeds?.call() ?? true)) return null;
    // The low four bits of a command are Windows' own.
    if (message == _wmSysCommand && wParam & 0xFFF0 == _scMinimize) {
      asked = true;
      // The window is minimised before this message is done with.
      Future<void>(() => asked = false);
    } else if (message == _wmSize &&
        wParam == _sizeMinimized &&
        (asked || winAndDown())) {
      // Not inside the message: the window may be hidden by this.
      Future<void>(() {
        if (!hearing.isDone) minimized();
      });
    }
    return null;
  });
}
