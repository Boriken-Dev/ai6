import 'dart:async';
import 'dart:ffi';
import 'dart:isolate';

import '../windows/session_lock.dart' show WindowsSessionLock;
import 'person_here.dart';
import 'system_person.dart' show pauseAfter;
import 'win32_person.dart' show SessionChanges;

// A message-only window on a thread of its own, as the clipboard's (`lib/src/files/win32_clipboard_thread.dart`): Windows tells a window of
// the session and of the power, and the app's windows are not caney's.

typedef _Handle = Pointer<Void>;

final class _Message extends Struct {
  external _Handle window;
  @Uint32()
  external int message;
  @UintPtr()
  external int wParam;
  @IntPtr()
  external int lParam;
  @Uint32()
  external int time;
  @Int32()
  external int x;
  @Int32()
  external int y;
}

// CWPSTRUCT.
final class _Sent extends Struct {
  @IntPtr()
  external int lParam;
  @UintPtr()
  external int wParam;
  @Uint32()
  external int message;
  external _Handle window;
}

final _user32 = DynamicLibrary.open('user32.dll');
final _kernel32 = DynamicLibrary.open('kernel32.dll');
final _wtsapi32 = DynamicLibrary.open('wtsapi32.dll');

final _allocate = _kernel32
    .lookupFunction<
      _Handle Function(Uint32, UintPtr),
      _Handle Function(int, int)
    >('GlobalAlloc');
final _free = _kernel32
    .lookupFunction<_Handle Function(_Handle), _Handle Function(_Handle)>(
      'GlobalFree',
    );
final _thisThread = _kernel32.lookupFunction<Uint32 Function(), int Function()>(
  'GetCurrentThreadId',
);
final _createWindow = _user32
    .lookupFunction<
      _Handle Function(
        Uint32,
        Pointer<Uint16>,
        Pointer<Uint16>,
        Uint32,
        Int32,
        Int32,
        Int32,
        Int32,
        _Handle,
        _Handle,
        _Handle,
        _Handle,
      ),
      _Handle Function(
        int,
        Pointer<Uint16>,
        Pointer<Uint16>,
        int,
        int,
        int,
        int,
        int,
        _Handle,
        _Handle,
        _Handle,
        _Handle,
      )
    >('CreateWindowExW');
final _destroyWindow = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'DestroyWindow',
    );
final _post = _user32
    .lookupFunction<
      Int32 Function(_Handle, Uint32, UintPtr, IntPtr),
      int Function(_Handle, int, int, int)
    >('PostMessageW');
final _peek = _user32
    .lookupFunction<
      Int32 Function(Pointer<_Message>, _Handle, Uint32, Uint32, Uint32),
      int Function(Pointer<_Message>, _Handle, int, int, int)
    >('PeekMessageW');
final _dispatch = _user32
    .lookupFunction<
      IntPtr Function(Pointer<_Message>),
      int Function(Pointer<_Message>)
    >('DispatchMessageW');
final _wait = _user32
    .lookupFunction<
      Uint32 Function(Uint32, Pointer<_Handle>, Uint32, Uint32, Uint32),
      int Function(int, Pointer<_Handle>, int, int, int)
    >('MsgWaitForMultipleObjectsEx');
typedef _SentHook = IntPtr Function(Int32, UintPtr, Pointer<Void>);
final _setHook = _user32
    .lookupFunction<
      _Handle Function(
        Int32,
        Pointer<NativeFunction<_SentHook>>,
        _Handle,
        Uint32,
      ),
      _Handle Function(int, Pointer<NativeFunction<_SentHook>>, _Handle, int)
    >('SetWindowsHookExW');
final _unhook = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'UnhookWindowsHookEx',
    );
final _nextHook = _user32
    .lookupFunction<
      IntPtr Function(_Handle, Int32, UintPtr, _Handle),
      int Function(_Handle, int, int, _Handle)
    >('CallNextHookEx');
// It returns a BOOL where a finalizer returns nothing: the value is left in a register and never read.
final _unhookAtEnd = NativeFinalizer(
  _user32.lookup<NativeFinalizerFunction>('UnhookWindowsHookEx'),
);
final _hearSession = _wtsapi32
    .lookupFunction<
      Int32 Function(_Handle, Uint32),
      int Function(_Handle, int)
    >('WTSRegisterSessionNotification');
final _unhearSession = _wtsapi32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'WTSUnRegisterSessionNotification',
    );
// A message-only window gets no broadcast, and a computer with modern standby broadcasts no sleep: it is asked for.
final _hearPower = _user32
    .lookupFunction<
      _Handle Function(_Handle, Uint32),
      _Handle Function(_Handle, int)
    >('RegisterSuspendResumeNotification');
final _unhearPower = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'UnregisterSuspendResumeNotification',
    );

const _wmPowerBroadcast = 0x0218, _wmSessionChange = 0x02B1;
// WM_APP.
const _askEnd = 0x8000;
const _pmRemove = 1, _whCallWndProc = 4, _qsAll = 0x04FF;
const _messageOnly = -3;

// How long one wait lasts, in milliseconds: an isolate that is told to end does so only between two calls.
const _slice = 200;

/// The thread [startSessionThread] made.
final class SessionThread {
  SessionThread._(this.window);

  /// The hidden window, as an address.
  final int window;

  /// Whether Windows tells it of the session, and of the power.
  bool lock = false, sleep = false;

  final _ended = Completer<void>();

  /// Ends the thread, and completes once it and its window are gone.
  Future<void> end() {
    if (!_ended.isCompleted) _post(Pointer.fromAddress(window), _askEnd, 0, 0);
    return _ended.future;
  }
}

/// What the thread asks Windows for; each says whether it was given. [pause] is before the next try of one that was not.
typedef SessionCalls = ({
  bool Function(int window) session,
  int Function(int window) power,
  Duration Function(int failures) pause,
});

// NOTIFY_FOR_THIS_SESSION, DEVICE_NOTIFY_WINDOW_HANDLE.
bool hearSession(int window) =>
    _hearSession(Pointer.fromAddress(window), 0) != 0;
int hearPower(int window) => _hearPower(Pointer.fromAddress(window), 0).address;

/// Hears the session and the power on a new thread; null when Windows gave no window. [tell] hears [PersonEvent.locked] at once where the
/// session is locked as it is heard.
Future<SessionThread?> startSessionThread(
  void Function(PersonEvent event) tell, {
  SessionCalls calls = (
    session: hearSession,
    power: hearPower,
    pause: pauseAfter,
  ),
}) async {
  final answers = ReceivePort('caney session');
  final ready = Completer<SessionThread?>();
  SessionThread? thread;
  answers.listen((message) {
    switch (message) {
      case (final int window, final bool session, final bool power):
        final now = thread ??= SessionThread._(window);
        now
          ..lock = session
          ..sleep = power;
        if (!ready.isCompleted) ready.complete(now);
      case final PersonEvent event:
        tell(event);
      // The isolate ended.
      case null:
        answers.close();
        thread?._ended.complete();
        if (!ready.isCompleted) ready.complete(null);
    }
  });
  try {
    await Isolate.spawn(
      _run,
      (answers.sendPort, calls),
      onExit: answers.sendPort,
      debugName: 'caney session',
    );
  } on Object {
    answers.close();
    return null;
  }
  return ready.future;
}

T _withFixed<T>(int bytes, T Function(_Handle memory) use) {
  // GPTR: fixed, and zero.
  final memory = _allocate(0x40, bytes);
  if (memory == nullptr) throw StateError('Out of memory.');
  try {
    return use(memory);
  } finally {
    _free(memory);
  }
}

final class _Hook implements Finalizable {}

// The whole life of the thread is this one call: a window's messages come to the thread that made it.
void _run((SendPort, SessionCalls) given) {
  final (answers, calls) = given;
  const name = 'Message';
  final window = _withFixed((name.length + 1) * 2, (memory) {
    memory.cast<Uint16>().asTypedList(name.length).setAll(0, name.codeUnits);
    return _createWindow(
      0,
      memory.cast(),
      nullptr,
      0,
      0,
      0,
      0,
      0,
      Pointer.fromAddress(_messageOnly),
      nullptr,
      nullptr,
      nullptr,
    );
  });
  if (window == nullptr) return;
  _withFixed(sizeOf<_Message>(), (memory) {
    _pump(answers, calls, window, memory.cast());
  });
}

void _pump(
  SendPort answers,
  SessionCalls calls,
  _Handle window,
  Pointer<_Message> message,
) {
  final changes = SessionChanges();
  void heard(int message, int wParam) {
    final event = switch (message) {
      _wmSessionChange => changes.session(wParam),
      _wmPowerBroadcast => SessionChanges.power(wParam),
      _ => null,
    };
    if (event != null) answers.send(event);
  }

  // The window's own procedure is Windows': the isolate may end before the window, and a call to code that is gone would end the app.
  // The hook goes with the isolate. It sees the messages that are sent; those that are posted come to the loop below.
  int sent(int code, int fromThread, Pointer<Void> details) {
    if (code >= 0) {
      final call = details.cast<_Sent>().ref;
      if (call.window == window) heard(call.message, call.wParam);
    }
    return _nextHook(nullptr, code, fromThread, details);
  }

  final procedure = NativeCallable<_SentHook>.isolateLocal(
    sent,
    exceptionalReturn: 0,
  );
  final hook = _setHook(
    _whCallWndProc,
    procedure.nativeFunction,
    nullptr,
    _thisThread(),
  );
  final hold = _Hook();
  if (hook != nullptr) _unhookAtEnd.attach(hold, hook, detach: hold);

  var session = false;
  var power = 0;
  var failures = 0;
  Duration? next = Duration.zero;
  final since = Stopwatch()..start();
  void ask() {
    if (!session && calls.session(window.address)) {
      session = true;
      // Read once a change would be told too.
      if (WindowsSessionLock().locked) {
        changes.locked = true;
        answers.send(PersonEvent.locked);
      }
    }
    if (power == 0) power = calls.power(window.address);
    answers.send((window.address, session, power != 0));
    next = session && power != 0
        ? null
        : since.elapsed + calls.pause(++failures);
  }

  var ended = false;
  while (!ended) {
    if (next case final time? when since.elapsed >= time) ask();
    while (!ended && _peek(message, nullptr, 0, 0, _pmRemove) != 0) {
      if (message.ref.window == window) {
        final kind = message.ref.message;
        ended = kind == _askEnd;
        heard(kind, message.ref.wParam);
      }
      _dispatch(message);
    }
    if (!ended) _wait(0, nullptr, _slice, _qsAll, 0);
  }
  if (session) _unhearSession(window);
  if (power != 0) _unhearPower(Pointer.fromAddress(power));
  _destroyWindow(window);
  if (hook != nullptr) {
    _unhookAtEnd.detach(hold);
    _unhook(hook);
  }
  procedure.close();
}
