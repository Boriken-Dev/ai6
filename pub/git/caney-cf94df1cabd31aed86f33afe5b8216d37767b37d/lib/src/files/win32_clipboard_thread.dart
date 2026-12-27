import 'dart:async';
import 'dart:ffi';
import 'dart:isolate';
import 'dart:typed_data';

import 'clipboard_system.dart' show reportClipboardError;
import 'clipboard_types.dart';
import 'win32_clipboard_owner.dart';

/// The thread that owns what the app puts on the clipboard, and hears its changes.
abstract interface class ClipboardThread {
  /// The window contents of the app's belong to.
  int get window;

  void watch(bool on);

  /// [ClipboardOwner.number] of the last [write].
  int? get number;

  /// Puts [formats] on the clipboard, those with no bytes as promises; false when another program holds it, or has changed it since its
  /// number was [since].
  Future<bool> write(
    int generation,
    List<(int format, Uint8List?)> formats, {
    required int since,
  });

  /// Takes the contents of the write [generation] off the clipboard; see [ClipboardOwner.clear].
  Future<bool> clear(int generation);

  /// Ends the thread. What it promised goes; what was there already stays.
  void end();
}

/// Starts a [ClipboardThread]; null when it did not.
typedef StartClipboardThread = Future<ClipboardThread?> Function({
  required void Function(ClipboardNews? news) onNews,
  required Future<Uint8List?> Function(int generation, int format) onRender,
  required void Function(int generation) onLost,
  required void Function() onGone,
});

final _user32 = DynamicLibrary.open('user32.dll');
final _kernel32 = DynamicLibrary.open('kernel32.dll');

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

// CWPSTRUCT: a message sent to a window of the thread, as a WH_CALLWNDPROC hook sees it.
final class _Sent extends Struct {
  @IntPtr()
  external int lParam;
  @UintPtr()
  external int wParam;
  @Uint32()
  external int message;
  external _Handle window;
}

final _globalAlloc = _kernel32
    .lookupFunction<
      _Handle Function(Uint32, UintPtr),
      _Handle Function(int, int)
    >('GlobalAlloc');
final _globalFree = _kernel32
    .lookupFunction<_Handle Function(_Handle), _Handle Function(_Handle)>(
      'GlobalFree',
    );
final _globalLock = _kernel32
    .lookupFunction<_Handle Function(_Handle), _Handle Function(_Handle)>(
      'GlobalLock',
    );
final _globalUnlock = _kernel32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'GlobalUnlock',
    );
final _globalSize = _kernel32
    .lookupFunction<UintPtr Function(_Handle), int Function(_Handle)>(
      'GlobalSize',
    );
final _sleep = _kernel32
    .lookupFunction<Void Function(Uint32), void Function(int)>('Sleep');
final _thisThread = _kernel32.lookupFunction<Uint32 Function(), int Function()>(
  'GetCurrentThreadId',
);
final _thisProcess = _kernel32
    .lookupFunction<Uint32 Function(), int Function()>('GetCurrentProcessId');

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
final _waitForMessage = _user32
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

final _listen = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'AddClipboardFormatListener',
    );
final _unlisten = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'RemoveClipboardFormatListener',
    );
final _openClipboard = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'OpenClipboard',
    );
final _closeClipboard = _user32
    .lookupFunction<Int32 Function(), int Function()>('CloseClipboard');
final _emptyClipboard = _user32
    .lookupFunction<Int32 Function(), int Function()>('EmptyClipboard');
final _setData = _user32
    .lookupFunction<
      _Handle Function(Uint32, _Handle),
      _Handle Function(int, _Handle)
    >('SetClipboardData');
final _getData = _user32
    .lookupFunction<_Handle Function(Uint32), _Handle Function(int)>(
      'GetClipboardData',
    );
final _formatAvailable = _user32
    .lookupFunction<Int32 Function(Uint32), int Function(int)>(
      'IsClipboardFormatAvailable',
    );
final _registerFormat = _user32
    .lookupFunction<
      Uint32 Function(Pointer<Uint16>),
      int Function(Pointer<Uint16>)
    >('RegisterClipboardFormatW');
final _owner = _user32.lookupFunction<_Handle Function(), _Handle Function()>(
  'GetClipboardOwner',
);
final _sequence = _user32.lookupFunction<Uint32 Function(), int Function()>(
  'GetClipboardSequenceNumber',
);
final _opener = _user32.lookupFunction<_Handle Function(), _Handle Function()>(
  'GetOpenClipboardWindow',
);
final _processOf = _user32
    .lookupFunction<
      Uint32 Function(_Handle, Pointer<Uint32>),
      int Function(_Handle, Pointer<Uint32>)
    >('GetWindowThreadProcessId');

const _wmRenderFormat = 0x0305,
    _wmDestroyClipboard = 0x0307,
    _wmClipboardUpdate = 0x031D;
// WM_APP and after: what the app's thread asks, and the block of a promise.
const _askWatch = 0x8000, _askWrite = 0x8001, _askEnd = 0x8002;
const _rendered = 0x8003, _askClear = 0x8004;
const _pmRemove = 1, _whCallWndProc = 4, _gmemMoveable = 2;
const _qsPosted = 0x0008, _qsAll = 0x04FF;
const _messageOnly = -3;

// How long one wait lasts, in milliseconds: an isolate that is told to end does so only between two calls.
const _slice = 200;

T _withFixed<T>(int bytes, T Function(_Handle memory) use) {
  // GPTR: fixed, and zero.
  final memory = _globalAlloc(0x40, bytes);
  if (memory == nullptr) throw StateError('Out of memory.');
  try {
    return use(memory);
  } finally {
    _globalFree(memory);
  }
}

T _withWide<T>(String text, T Function(Pointer<Uint16> wide) use) =>
    _withFixed((text.length + 1) * 2, (memory) {
      memory.cast<Uint16>().asTypedList(text.length).setAll(0, text.codeUnits);
      return use(memory.cast());
    });

int _blockOf(Uint8List bytes) {
  final handle = _globalAlloc(_gmemMoveable, bytes.isEmpty ? 1 : bytes.length);
  if (handle == nullptr) return 0;
  final at = _globalLock(handle);
  if (at == nullptr) {
    _globalFree(handle);
    return 0;
  }
  at.cast<Uint8>().asTypedList(bytes.length).setAll(0, bytes);
  _globalUnlock(handle);
  return handle.address;
}

void _freeBlock(int block) => _globalFree(Pointer.fromAddress(block));

/// Win32's calls for the window [window].
final class Win32OwnerCalls implements ClipboardOwnerCalls {
  Win32OwnerCalls(this.window);

  final int window;
  final _names = <String, int>{};

  _Handle get _window => Pointer.fromAddress(window);

  @override
  int named(String name) =>
      _names[name] ??= _withWide(name, (wide) => _registerFormat(wide));

  @override
  bool open() => _openClipboard(_window) != 0;

  @override
  bool empty() => _emptyClipboard() != 0;

  @override
  bool put(int format, int block) =>
      _setData(format, Pointer.fromAddress(block)) != nullptr || block == 0;

  @override
  void close() => _closeClipboard();

  @override
  void wait() => _sleep(10);

  @override
  void free(int block) => _freeBlock(block);

  @override
  bool available(int format) => format != 0 && _formatAvailable(format) != 0;

  @override
  int? firstWord(int format) {
    final block = _getData(format);
    if (block == nullptr || _globalSize(block) < 4) return null;
    final at = _globalLock(block);
    if (at == nullptr) return null;
    final word = at.cast<Uint32>().value;
    _globalUnlock(block);
    return word;
  }

  bool _isOfApp(_Handle window) =>
      window != nullptr &&
      _withFixed(4, (memory) {
        _processOf(window, memory.cast());
        return memory.cast<Uint32>().value == _thisProcess();
      });

  @override
  bool changedSince(int sequence) =>
      _sequence() != sequence && _owner().address != window;

  @override
  int get sequence => _sequence();

  @override
  bool get owns => _owner().address == window;

  @override
  bool get isOwn => _isOfApp(_owner());

  @override
  bool get openedByApp => _isOfApp(_opener());
}

typedef _Start = ({
  SendPort answers,
  Duration patience,
  bool listens,
  ClipboardOwnerCalls Function(int window) calls,
});

// What the thread sends: its window (0 when it has none), or one of these.
typedef _News = ({ClipboardNews? news});
typedef _Render = ({int generation, int format, int id});
typedef _Lost = ({int lost});
typedef _Wrote = ({int generation, bool written, int? number});
typedef _Cleared = ({int generation, bool cleared});

/// Starts the clipboard's thread. [patience] is how long a program that pastes waits for what was promised, for all it asks in one paste.
/// [onGone] tells that the thread ended although nobody asked it to. [calls] makes the clipboard's calls in the new isolate, and
/// [listens] false hears no change of the system's clipboard: a test's.
Future<ClipboardThread?> startClipboardThread({
  required void Function(ClipboardNews? news) onNews,
  required Future<Uint8List?> Function(int generation, int format) onRender,
  required void Function(int generation) onLost,
  required void Function() onGone,
  Duration patience = const Duration(seconds: 10),
  ClipboardOwnerCalls Function(int window) calls = Win32OwnerCalls.new,
  bool listens = true,
}) async {
  final answers = ReceivePort('caney clipboard');
  final ready = Completer<ClipboardThread?>();
  _Thread? thread;
  answers.listen((message) async {
    switch (message) {
      case 0:
        answers.close();
        ready.complete(null);
      case final int window:
        ready.complete(thread = _Thread(window));
      case final _News it:
        onNews(it.news);
      case final _Lost it:
        onLost(it.lost);
      case final _Wrote it:
        thread!
          ..number = it.number
          .._writes.remove(it.generation)?.complete(it.written);
      case final _Cleared it:
        thread!._clears.remove(it.generation)?.complete(it.cleared);
      case final _Render it:
        Uint8List? bytes;
        try {
          // Always answered in time by an app that runs: an answer owed is an app that hangs.
          bytes = await onRender(it.generation, it.format)
              .then<Uint8List?>((bytes) => bytes)
              .timeout(patience, onTimeout: () => null);
        } catch (error, stack) {
          reportClipboardError(error, stack, 'while giving pasted contents');
        }
        thread!._post(_rendered, it.id, bytes == null ? 0 : _blockOf(bytes));
      // The isolate ended.
      case null:
        answers.close();
        if (thread?._gone() ?? false) onGone();
        if (!ready.isCompleted) ready.complete(null);
    }
  });
  await Isolate.spawn(
    _run,
    (
      answers: answers.sendPort,
      patience: patience,
      listens: listens,
      calls: calls,
    ),
    onExit: answers.sendPort,
    debugName: 'caney clipboard',
  );
  return ready.future;
}

final class _Thread implements ClipboardThread {
  _Thread(this.window);

  @override
  final int window;
  final _writes = <int, Completer<bool>>{};
  final _clears = <int, Completer<bool>>{};
  bool _ended = false;

  @override
  int? number;

  // A block that does not get there is freed.
  bool _post(int message, int first, int block) {
    if (!_ended && _postTo(window, message, first, block)) return true;
    if (block != 0 && message == _rendered) _freeBlock(block);
    return false;
  }

  @override
  void watch(bool on) => _post(_askWatch, on ? 1 : 0, 0);

  @override
  Future<bool> write(
    int generation,
    List<(int, Uint8List?)> formats, {
    required int since,
  }) {
    // The count, the clipboard's number, then a format and its block each.
    final list = _globalAlloc(0x40, 8 * (2 + 2 * formats.length));
    if (list == nullptr) return Future.value(false);
    final numbers = list.cast<Int64>();
    numbers.value = formats.length;
    numbers[1] = since;
    var enough = true;
    for (final (at, (format, bytes)) in formats.indexed) {
      final block = bytes == null ? 0 : _blockOf(bytes);
      if (bytes != null && block == 0) enough = false;
      numbers[2 + 2 * at] = format;
      numbers[3 + 2 * at] = block;
    }
    final done = _writes[generation] = Completer();
    if (enough && _post(_askWrite, generation, list.address)) {
      return done.future;
    }
    for (final (_, block) in _takeList(list.address).formats) {
      if (block != 0) _freeBlock(block);
    }
    _writes.remove(generation);
    return Future.value(false);
  }

  @override
  Future<bool> clear(int generation) {
    if (_clears[generation] case final asked?) return asked.future;
    if (!_post(_askClear, generation, 0)) return Future.value(false);
    return (_clears[generation] = Completer()).future;
  }

  // Whether it was to go on.
  bool _gone() {
    final early = !_ended;
    _ended = true;
    for (final asked in [..._writes.values, ..._clears.values]) {
      asked.complete(false);
    }
    _writes.clear();
    _clears.clear();
    return early;
  }

  @override
  void end() {
    _post(_askEnd, 0, 0);
    _ended = true;
  }
}

bool _postTo(int window, int message, int first, int second) =>
    _post(Pointer.fromAddress(window), message, first, second) != 0;

({int since, List<(int, int)> formats}) _takeList(int address) {
  final list = Pointer<Int64>.fromAddress(address);
  final formats = [
    for (var at = 0; at < list.value; at++)
      (list[2 + 2 * at], list[3 + 2 * at]),
  ];
  final since = list[1];
  _globalFree(list.cast());
  return (since: since, formats: formats);
}

final class _Hook implements Finalizable {}

// The whole life of the thread is this one call: a window's messages come to the thread that made it.
void _run(_Start start) {
  final window = _withWide(
    'Message',
    (name) => _createWindow(
      0,
      name,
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
    ),
  );
  start.answers.send(window.address);
  if (window == nullptr) return;
  _withFixed(sizeOf<_Message>(), (memory) {
    _pump(start, window, memory.cast());
  });
}

void _pump(_Start start, _Handle window, Pointer<_Message> message) {
  final send = start.answers.send;
  var ask = 0;
  final patience = PastePatience(start.patience);
  // A wait takes messages from the window, and Windows may then ask for another format inside it: each answer is kept for its own wait.
  final waiting = <int>{}, came = <int, int>{};

  void answered(int id, int block) {
    patience.answered(id);
    if (waiting.contains(id)) {
      came[id] = block;
    } else if (block != 0) {
      _freeBlock(block);
    }
  }

  int fetch(int generation, int format) {
    final left = patience.left(generation);
    if (left == Duration.zero) return 0;
    final id = ++ask;
    waiting.add(id);
    send((generation: generation, format: format, id: id));
    final since = Stopwatch()..start();
    int? block;
    while (true) {
      while (_peek(message, window, _rendered, _rendered, _pmRemove) != 0) {
        answered(message.ref.wParam, message.ref.lParam);
      }
      block = came.remove(id);
      final more = (left - since.elapsed).inMilliseconds;
      if (block != null || more <= 0) break;
      _waitForMessage(0, nullptr, more < _slice ? more : _slice, _qsPosted, 0);
    }
    waiting.remove(id);
    patience.ended(id, answered: block != null);
    return block ?? 0;
  }

  final owner = ClipboardOwner(
    start.calls(window.address),
    onNews: (news) => send((news: news)),
    fetch: fetch,
    onLost: (generation) => send((lost: generation)),
  );

  // The window's own procedure is Windows': the isolate may end before the window, and a call to code that is gone would end the app.
  // The hook goes with the isolate.
  _Handle hook = nullptr;
  int sent(int code, int fromThread, Pointer<Void> details) {
    if (code >= 0) {
      final call = details.cast<_Sent>().ref;
      if (call.window == window) {
        if (call.message == _wmRenderFormat) {
          owner.render(call.wParam);
        } else if (call.message == _wmDestroyClipboard) {
          owner.emptied();
        }
      }
    }
    return _nextHook(hook, code, fromThread, details);
  }

  final procedure = NativeCallable<_SentHook>.isolateLocal(
    sent,
    exceptionalReturn: 0,
  );
  hook = _setHook(
    _whCallWndProc,
    procedure.nativeFunction,
    nullptr,
    _thisThread(),
  );
  final hold = _Hook();
  if (hook != nullptr) _unhookAtEnd.attach(hold, hook, detach: hold);

  var listening = false;
  void listen(bool on) {
    if (on == listening || !start.listens) return;
    listening = (on ? _listen(window) : _unlisten(window)) != 0 && on;
  }

  var ended = false;
  while (!ended) {
    while (!ended && _peek(message, nullptr, 0, 0, _pmRemove) != 0) {
      final kind = message.ref.message;
      final first = message.ref.wParam;
      final second = message.ref.lParam;
      if (message.ref.window != window) {
        _dispatch(message);
        continue;
      }
      switch (kind) {
        case _wmClipboardUpdate:
          if (listening) owner.changed();
        case _askWatch:
          listen(first != 0);
        case _askWrite:
          final (:since, :formats) = _takeList(second);
          final written = owner.write(first, formats, since: since);
          send((generation: first, written: written, number: owner.number));
        case _askClear:
          send((generation: first, cleared: owner.clear(first)));
        case _rendered:
          answered(first, second);
        case _askEnd:
          ended = true;
        default:
          _dispatch(message);
      }
    }
    if (!ended) _waitForMessage(0, nullptr, _slice, _qsAll, 0);
  }
  listen(false);
  _destroyWindow(window);
  if (hook != nullptr) {
    _unhookAtEnd.detach(hold);
    _unhook(hook);
  }
  procedure.close();
}
