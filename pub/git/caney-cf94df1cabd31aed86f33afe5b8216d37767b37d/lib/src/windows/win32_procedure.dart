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

const _wmClose = 0x10;

/// Calls [closing] at each request to close [window], and nobody after it hears the request. Flutter's engine makes one to the only window of the
/// process a request to end the app, and tells the window's delegate nothing; it counts hidden windows and those that Windows or a driver
/// made, so which one it does differs from computer to computer.
ProcedureBefore takeCloses(Pointer<Void> window, void Function() closing) =>
    ProcedureBefore(window, (message, _, _) {
      if (message != _wmClose) return null;
      closing();
      return 0;
    });
