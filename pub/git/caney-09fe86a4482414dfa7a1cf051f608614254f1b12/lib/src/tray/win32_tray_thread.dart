import 'dart:async';
import 'dart:ffi';
import 'dart:io' show pid;
import 'dart:isolate';
import 'dart:typed_data';

// The icon and its menu on a thread of their own: a menu holds the thread it is opened on until it is closed, and the app goes on drawing.
//
// The window is a hidden one of the desktop and no message-only one: `TaskbarCreated`, which says that the taskbar is a new one, is told to
// the desktop's windows alone.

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

/// NOTIFYICONDATAW.
final class TrayIconData extends Struct {
  @Uint32()
  external int bytes;
  external Pointer<Void> window;
  @Uint32()
  external int id;
  @Uint32()
  external int flags;
  @Uint32()
  external int message;
  external Pointer<Void> icon;
  @Array(128)
  external Array<Uint16> tooltip;
  @Uint32()
  external int state;
  @Uint32()
  external int stateMask;
  @Array(256)
  external Array<Uint16> info;
  @Uint32()
  external int version;
  @Array(64)
  external Array<Uint16> infoTitle;
  @Uint32()
  external int infoFlags;
  @Array(16)
  external Array<Uint8> guid;
  external Pointer<Void> balloonIcon;
}

final _user32 = DynamicLibrary.open('user32.dll');
final _kernel32 = DynamicLibrary.open('kernel32.dll');
final _shell32 = DynamicLibrary.open('shell32.dll');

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
final _waitOne = _kernel32
    .lookupFunction<
      Uint32 Function(_Handle, Uint32),
      int Function(_Handle, int)
    >('WaitForSingleObject');
final _createEvent = _kernel32
    .lookupFunction<
      _Handle Function(_Handle, Int32, Int32, _Handle),
      _Handle Function(_Handle, int, int, _Handle)
    >('CreateEventW');
final _setEvent = _kernel32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>('SetEvent');
final _closeHandle = _kernel32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'CloseHandle',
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
final _findWindow = _user32
    .lookupFunction<
      _Handle Function(_Handle, _Handle, Pointer<Uint16>, Pointer<Uint16>),
      _Handle Function(_Handle, _Handle, Pointer<Uint16>, Pointer<Uint16>)
    >('FindWindowExW');
final _destroyWindow = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'DestroyWindow',
    );
final _registerMessage = _user32
    .lookupFunction<
      Uint32 Function(Pointer<Uint16>),
      int Function(Pointer<Uint16>)
    >('RegisterWindowMessageW');
final _letThrough = _user32
    .lookupFunction<
      Int32 Function(_Handle, Uint32, Uint32, _Handle),
      int Function(_Handle, int, int, _Handle)
    >('ChangeWindowMessageFilterEx');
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
typedef _HookCall = IntPtr Function(Int32, UintPtr, Pointer<Void>);
final _setHook = _user32
    .lookupFunction<
      _Handle Function(
        Int32,
        Pointer<NativeFunction<_HookCall>>,
        _Handle,
        Uint32,
      ),
      _Handle Function(int, Pointer<NativeFunction<_HookCall>>, _Handle, int)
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
final _setForeground = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'SetForegroundWindow',
    );
final _metric = _user32
    .lookupFunction<Int32 Function(Int32), int Function(int)>(
      'GetSystemMetrics',
    );
final _popup = _user32
    .lookupFunction<
      Int32 Function(_Handle, Uint32, Int32, Int32, _Handle, _Handle),
      int Function(_Handle, int, int, int, _Handle, _Handle)
    >('TrackPopupMenuEx');
final _endMenu = _user32.lookupFunction<Int32 Function(), int Function()>(
  'EndMenu',
);
final _destroyMenu = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'DestroyMenu',
    );
final _destroyIcon = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'DestroyIcon',
    );
final _notify = _shell32
    .lookupFunction<
      Int32 Function(Uint32, Pointer<TrayIconData>),
      int Function(int, Pointer<TrayIconData>)
    >('Shell_NotifyIconW');

/// What is done with the taskbar and the screen, which no test does. Addresses, since it goes to another isolate.
typedef TrayShell = ({
  /// `Shell_NotifyIcon`, with the address of a [TrayIconData].
  bool Function(int message, int data) notify,

  /// Whether there is a taskbar.
  bool Function() taskbar,

  /// Opens the menu at a point and holds until it is closed: the line chosen, or 0.
  int Function(int menu, int x, int y, int window) popup,
  void Function(int window) toFront,

  /// Before the next try of an icon that was refused.
  Duration Function(int failures) pause,

  /// How long the first icon may be refused before that is told: the taskbar comes up as the person signs in.
  Duration patience,
});

const TrayShell realTrayShell = (
  notify: _realNotify,
  taskbar: _realTaskbar,
  popup: _realPopup,
  toFront: _realToFront,
  pause: trayPause,
  patience: Duration(seconds: 8),
);

bool _realNotify(int message, int data) =>
    _notify(message, Pointer.fromAddress(data)) != 0;

// Where `Shell_NotifyIcon` looks for it too.
bool _realTaskbar() =>
    _withText(
      'Shell_TrayWnd',
      (kind) => _findWindow(nullptr, nullptr, kind, nullptr),
    ) !=
    nullptr;

int _realPopup(int menu, int x, int y, int window) => _popup(
  Pointer.fromAddress(menu),
  // TPM_RETURNCMD, TPM_RIGHTBUTTON, and to the left of the point where the system's menus open so (SM_MENUDROPALIGNMENT).
  0x102 | (_metric(40) != 0 ? 8 : 0),
  x,
  y,
  Pointer.fromAddress(window),
  nullptr,
);

void _realToFront(int window) => _setForeground(Pointer.fromAddress(window));

Duration trayPause(int failures) => failures > 6
    ? const Duration(seconds: 30)
    : Duration(milliseconds: 125 << failures);

const trayAdd = 0, trayModify = 1, trayDelete = 2, trayFocus = 3;
const _setVersion = 4;

/// What the taskbar says of the icon is posted to the window as this (WM_APP and a number).
const trayCallback = 0x8010;
const _askEnd = 0x8000, _askLook = 0x8001, _askMenu = 0x8002;

const _contextMenu = 0x7B, _select = 0x400, _keySelect = 0x401;
const _wmEndSession = 0x16, _wmSettingChange = 0x1A, _wmDisplayChange = 0x7E;
const _wmThemeChanged = 0x31A;

const _id = 1;

// How long one wait lasts, in milliseconds: an isolate that is told to end does so only between two calls.
const _slice = 200;

// How often the taskbar is looked for: it says as it comes and not as it goes.
const _lookAfter = Duration(seconds: 1);

sealed class TrayEvent {
  const TrayEvent();
}

/// The taskbar took the icon, or refuses it.
final class TrayThere extends TrayEvent {
  const TrayThere(this.there);
  final bool there;
}

final class TrayOpened extends TrayEvent {
  const TrayOpened();
}

/// The menu is wanted: [TrayThread.menu] with [serial].
final class TrayMenuWanted extends TrayEvent {
  const TrayMenuWanted(this.serial);
  final int serial;
}

/// The menu closed, with the [line] chosen or 0.
final class TrayMenuClosed extends TrayEvent {
  const TrayMenuClosed(this.serial, this.line);
  final int serial, line;
}

/// The bar may look otherwise, or have another size.
final class TrayBarChanged extends TrayEvent {
  const TrayBarChanged();
}

/// The session ends, which waits for [TrayThread.settled].
final class TraySessionEnds extends TrayEvent {
  const TraySessionEnds();
}

/// The thread [startTrayThread] made.
final class TrayThread {
  TrayThread._(this.window, this._settled);

  /// The hidden window, as an address.
  final int window;
  final _Handle _settled;
  final _ended = Completer<void>();

  bool _tell(int message, int wParam, int lParam) =>
      !_ended.isCompleted &&
      _post(Pointer.fromAddress(window), message, wParam, lParam) != 0;

  /// Shows [icon] with [tooltip], and has the icon destroyed once another is shown.
  void look(int icon, String tooltip) {
    final units = Uint16List.fromList([...trayTooltip(tooltip).codeUnits, 0]);
    final memory = _allocate(0x40, units.length * 2);
    if (memory != nullptr) {
      memory.cast<Uint16>().asTypedList(units.length).setAll(0, units);
      if (_tell(_askLook, icon, memory.address)) return;
      _free(memory);
    }
    _destroyIcon(Pointer.fromAddress(icon));
  }

  /// Opens [menu] (0: none after all), and destroys it once it is closed.
  void menu(int serial, int menu) {
    if (!_tell(_askMenu, menu, serial) && menu != 0) {
      _destroyMenu(Pointer.fromAddress(menu));
    }
  }

  /// Lets the end of the session go on.
  void settled() => _setEvent(_settled);

  /// Takes the icon away while the process ends.
  void endAtOnce({TrayShell shell = realTrayShell}) =>
      _withFixed(sizeOf<TrayIconData>(), (memory) {
        memory.cast<TrayIconData>().ref
          ..bytes = sizeOf<TrayIconData>()
          ..window = Pointer.fromAddress(window)
          ..id = _id;
        shell.notify(trayDelete, memory.address);
      });

  /// Takes the icon away, and completes once the thread and its window are gone.
  Future<void> end() {
    _tell(_askEnd, 0, 0);
    return _ended.future;
  }
}

/// [tooltip] as the taskbar takes it: 127 units at most, and no half of a character.
String trayTooltip(String tooltip) {
  final text = tooltip.replaceAll('\u0000', '');
  if (text.length <= 127) return text;
  final end = text.codeUnitAt(126) & 0xFC00 == 0xD800 ? 126 : 127;
  return text.substring(0, end);
}

/// Starts the thread, with no icon yet: [TrayThread.look] brings it. Null when Windows gave no window. With [opens] a click opens the app, else
/// the menu.
Future<TrayThread?> startTrayThread(
  void Function(TrayEvent event) tell, {
  required bool opens,
  TrayShell shell = realTrayShell,
}) async {
  final settled = _createEvent(nullptr, 1, 0, nullptr);
  final answers = ReceivePort('caney tray');
  final ready = Completer<TrayThread?>();
  TrayThread? thread;
  answers.listen((message) {
    switch (message) {
      case final int window:
        ready.complete(thread = TrayThread._(window, settled));
      case final TrayEvent event:
        tell(event);
      // The isolate ended.
      case null:
        answers.close();
        _closeHandle(settled);
        thread?._ended.complete();
        if (!ready.isCompleted) ready.complete(null);
    }
  });
  try {
    await Isolate.spawn(
      _run,
      (
        answers: answers.sendPort,
        shell: shell,
        settled: settled.address,
        opens: opens,
      ),
      onExit: answers.sendPort,
      debugName: 'caney tray',
    );
  } on Object {
    answers.close();
    _closeHandle(settled);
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

T _withText<T>(String text, T Function(Pointer<Uint16> text) use) =>
    _withFixed((text.length + 1) * 2, (memory) {
      memory.cast<Uint16>().asTypedList(text.length).setAll(0, text.codeUnits);
      return use(memory.cast());
    });

final class _Hook implements Finalizable {}

typedef _Given = ({SendPort answers, TrayShell shell, int settled, bool opens});

// The whole life of the thread is this one call: a window's messages come to the thread that made it.
void _run(_Given given) => _withFixed(
  sizeOf<TrayIconData>(),
  (data) => _withFixed(
    sizeOf<_Message>(),
    (message) => _Thread(given, data.cast(), message.cast()).run(),
  ),
);

final class _Thread {
  _Thread(this._given, this._data, this._message);

  final _Given _given;
  final Pointer<TrayIconData> _data;
  final Pointer<_Message> _message;
  final _since = Stopwatch()..start();
  late final _Handle _window;
  late final int _taskbarCreated;

  bool _ended = false, _there = false, _bar = true, _isOpen = false;
  Duration _looked = Duration.zero;
  bool? _told;
  int _failures = 0;
  Duration? _next;

  int _serial = 0;
  Duration? _askedMenu;
  (int x, int y) _at = (0, 0);
  (int serial, int menu)? _toOpen;
  Duration? _keyed;

  void _tell(TrayEvent event) => _given.answers.send(event);

  void run() {
    // Of this process alone, for one that a hot restart left behind.
    final title = 'caney tray $pid';
    final made = _withText('Static', (kind) {
      return _withText(title, (title) {
        _data.ref
          ..bytes = sizeOf<TrayIconData>()
          ..id = _id;
        for (
          var left = _findWindow(nullptr, nullptr, kind, title);
          left != nullptr;
          left = _findWindow(nullptr, left, kind, title)
        ) {
          _data.ref.window = left;
          _given.shell.notify(trayDelete, _data.address);
        }
        // WS_EX_TOOLWINDOW, WS_POPUP: in no list of windows, were it ever shown.
        return _createWindow(
          0x80,
          kind,
          title,
          0x80000000,
          0,
          0,
          0,
          0,
          nullptr,
          nullptr,
          nullptr,
          nullptr,
        );
      });
    });
    if (made == nullptr) return;
    _window = made;
    _taskbarCreated = _withText('TaskbarCreated', _registerMessage.call);
    // The taskbar runs with the person's plain rights: an app with more hears nothing of it unasked (MSGFLT_ALLOW).
    _letThrough(_window, _taskbarCreated, 1, nullptr);
    _letThrough(_window, trayCallback, 1, nullptr);
    _data.ref
      ..window = _window
      ..message = trayCallback;

    // The window's own procedure is Windows': the isolate may end before the window, and a call to code that is gone would end the app.
    // The hooks go with the isolate. WH_CALLWNDPROC sees what is sent, WH_GETMESSAGE what is posted, in the loop of an open menu too.
    int sent(int code, int fromThread, Pointer<Void> details) {
      if (code >= 0) {
        final call = details.cast<_Sent>().ref;
        if (call.window == _window) {
          _heard(call.message, call.wParam, call.lParam);
        }
      }
      return _nextHook(nullptr, code, fromThread, details);
    }

    int taken(int code, int removed, Pointer<Void> details) {
      if (code >= 0 && removed == 1) {
        final posted = details.cast<_Message>().ref;
        if (posted.window == _window) {
          _heard(posted.message, posted.wParam, posted.lParam);
        }
      }
      return _nextHook(nullptr, code, removed, details);
    }

    final procedures = [
      for (final hook in [sent, taken])
        NativeCallable<_HookCall>.isolateLocal(hook, exceptionalReturn: 0),
    ];
    final hold = _Hook();
    final hooks = [
      for (final (at, kind) in const [4, 3].indexed)
        _setHook(kind, procedures[at].nativeFunction, nullptr, _thisThread()),
    ];
    for (final hook in hooks) {
      if (hook != nullptr) _unhookAtEnd.attach(hold, hook, detach: hold);
    }
    if (hooks.every((hook) => hook != nullptr)) {
      _given.answers.send(_window.address);
      _pump();
    }
    _given.shell.notify(trayDelete, _data.address);
    if (_data.ref.icon != nullptr) _destroyIcon(_data.ref.icon);
    _destroyWindow(_window);
    _unhookAtEnd.detach(hold);
    for (final hook in hooks) {
      if (hook != nullptr) _unhook(hook);
    }
    for (final procedure in procedures) {
      procedure.close();
    }
  }

  void _pump() {
    while (!_ended) {
      if (_since.elapsed - _looked >= _lookAfter) _lookForBar();
      if (_next case final time? when _since.elapsed >= time) _put();
      while (!_ended && _peek(_message, nullptr, 0, 0, 1) != 0) {
        _dispatch(_message);
      }
      if (_toOpen != null && !_ended) {
        _open();
      } else if (!_ended) {
        _wait(0, nullptr, _slice, 0x04FF, 0);
      }
    }
    if (_toOpen case (_, final menu)? when menu != 0) {
      _destroyMenu(Pointer.fromAddress(menu));
    }
  }

  void _lookForBar() {
    _looked = _since.elapsed;
    final bar = _given.shell.taskbar();
    if (bar == _bar) return;
    _bar = bar;
    _renew();
  }

  // The icon went with its taskbar.
  void _renew() {
    _there = false;
    _failures = 0;
    _put();
  }

  void _heard(int message, int wParam, int lParam) {
    if (message == _taskbarCreated) return _renew();
    switch (message) {
      case trayCallback:
        _icon(lParam & 0xFFFF, wParam);
      case _askLook:
        _look(Pointer.fromAddress(wParam), Pointer.fromAddress(lParam));
      case _askMenu:
        _askedMenu = null;
        if (wParam == 0) return;
        // The app may have been busy, and answer several at once: the last one is the one to open, and none beside one that is open.
        if (_isOpen) return _drop((lParam, wParam));
        if (_toOpen case final before?) _drop(before);
        _toOpen = (lParam, wParam);
      case _askEnd:
        _ended = true;
        _endMenu();
      case _wmSettingChange || _wmDisplayChange || _wmThemeChanged:
        _tell(const TrayBarChanged());
      case _wmEndSession when wParam != 0:
        // The process is ended once every window has answered.
        _tell(const TraySessionEnds());
        _waitOne(Pointer.fromAddress(_given.settled), 3500);
    }
  }

  void _icon(int event, int place) {
    switch (event) {
      case _select || _keySelect:
        if (event == _keySelect) {
          // Enter is told twice.
          final now = _since.elapsed;
          final last = _keyed;
          _keyed = now;
          if (last != null && now - last < const Duration(milliseconds: 400)) {
            return;
          }
        }
        // While the click still allows it: from here on the app may bring any window of its own to the front.
        _given.shell.toFront(_window.address);
        _given.opens ? _tell(const TrayOpened()) : _want(place);
      case _contextMenu:
        _given.shell.toFront(_window.address);
        _want(place);
    }
  }

  // One menu at a time: the app is asked for its lines, and the menu opens as they come.
  void _want(int place) {
    final asked = _askedMenu;
    if (_toOpen != null ||
        _isOpen ||
        asked != null && _since.elapsed - asked < const Duration(seconds: 3)) {
      return;
    }
    _askedMenu = _since.elapsed;
    _at = (place.toSigned(16), (place >> 16).toSigned(16));
    _tell(TrayMenuWanted(++_serial));
  }

  void _drop((int serial, int menu) menu) {
    _destroyMenu(Pointer.fromAddress(menu.$2));
    _tell(TrayMenuClosed(menu.$1, 0));
  }

  void _open() {
    final (serial, menu) = _toOpen!;
    final (x, y) = _at;
    _toOpen = null;
    _isOpen = true;
    final line = _given.shell.popup(menu, x, y, _window.address);
    _isOpen = false;
    _destroyMenu(Pointer.fromAddress(menu));
    // Where nothing was chosen the keyboard goes back to the taskbar.
    if (line == 0) _given.shell.notify(trayFocus, _data.address);
    _tell(TrayMenuClosed(serial, line));
  }

  void _look(_Handle icon, Pointer<Uint16> tooltip) {
    final data = _data.ref;
    final before = data.icon;
    data.icon = icon;
    var at = 0;
    for (; at < 127 && tooltip[at] != 0; at++) {
      data.tooltip[at] = tooltip[at];
    }
    data.tooltip[at] = 0;
    _free(tooltip.cast());
    _put();
    // The taskbar has a copy.
    if (before != nullptr) _destroyIcon(before);
  }

  void _put() {
    final data = _data.ref;
    if (data.icon == nullptr) return;
    // NIF_MESSAGE, NIF_ICON, NIF_TIP, NIF_SHOWTIP.
    data.flags = 0x87;
    final notify = _given.shell.notify;
    if (_there) {
      if (notify(trayModify, _data.address)) return;
      _there = false;
    }
    // A busy taskbar may take the icon and answer too late, and then refuses it as one that it has.
    _there =
        notify(trayAdd, _data.address) || notify(trayModify, _data.address);
    if (_there) {
      // NOTIFYICON_VERSION_4.
      data.version = 4;
      notify(_setVersion, _data.address);
      _next = null;
      _failures = 0;
      _say(true);
    } else {
      _next = _since.elapsed + _given.shell.pause(++_failures);
      if (_told == true || _since.elapsed >= _given.shell.patience) {
        _say(false);
      }
    }
  }

  void _say(bool there) {
    if (_told == there) return;
    _told = there;
    _tell(TrayThere(there));
  }
}
