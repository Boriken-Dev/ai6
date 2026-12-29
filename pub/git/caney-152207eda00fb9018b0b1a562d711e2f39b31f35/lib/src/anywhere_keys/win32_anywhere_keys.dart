import 'dart:async';
import 'dart:ffi';
import 'dart:io' show pid;
import 'dart:isolate';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart' show SingleActivator;

import '../shell/anywhere_key.dart';
import '../win32_memory.dart';
import 'anywhere_system.dart';

typedef _Handle = Pointer<Void>;

// MSG.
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

final _user32 = DynamicLibrary.open('user32.dll');
final _kernel32 = DynamicLibrary.open('kernel32.dll');
final _thisThread = _kernel32.lookupFunction<Uint32 Function(), int Function()>(
  'GetCurrentThreadId',
);
// A leaf, so that nothing of Dart's comes between a call and its error.
final _lastError = _kernel32.lookupFunction<Uint32 Function(), int Function()>(
  'GetLastError',
  isLeaf: true,
);
final _makeEvent = _kernel32
    .lookupFunction<
      _Handle Function(_Handle, Int32, Int32, _Handle),
      _Handle Function(_Handle, int, int, _Handle)
    >('CreateEventW');
final _closeHandle = _kernel32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'CloseHandle',
    );
// As the engine goes Dart waits for every thread of its own, and one that waits for a key would wait for ever. SetEvent, whose answer nobody
// hears.
final _wakeAtEnd = NativeFinalizer(_kernel32.lookup('SetEvent'));
final _allowFront = _user32
    .lookupFunction<Int32 Function(Uint32), int Function(int)>(
      'AllowSetForegroundWindow',
    );
final _register = _user32
    .lookupFunction<
      Int32 Function(_Handle, Int32, Uint32, Uint32),
      int Function(_Handle, int, int, int)
    >('RegisterHotKey');
final _unregister = _user32
    .lookupFunction<Int32 Function(_Handle, Int32), int Function(_Handle, int)>(
      'UnregisterHotKey',
    );
final _post = _user32
    .lookupFunction<
      Int32 Function(Uint32, Uint32, UintPtr, IntPtr),
      int Function(int, int, int, int)
    >('PostThreadMessageW');
final _peek = _user32
    .lookupFunction<
      Int32 Function(Pointer<_Message>, _Handle, Uint32, Uint32, Uint32),
      int Function(Pointer<_Message>, _Handle, int, int, int)
    >('PeekMessageW');
final _wait = _user32
    .lookupFunction<
      Uint32 Function(Uint32, Pointer<_Handle>, Uint32, Uint32, Uint32),
      int Function(int, Pointer<_Handle>, int, int, int)
    >('MsgWaitForMultipleObjectsEx');
final _layouts = _user32
    .lookupFunction<
      Int32 Function(Int32, Pointer<_Handle>),
      int Function(int, Pointer<_Handle>)
    >('GetKeyboardLayoutList');
final _layoutOf = _user32
    .lookupFunction<_Handle Function(Uint32), _Handle Function(int)>(
      'GetKeyboardLayout',
    );
final _keyOf = _user32
    .lookupFunction<
      Int16 Function(Uint16, _Handle),
      int Function(int, _Handle)
    >('VkKeyScanExW');
final _scanOf = _user32
    .lookupFunction<
      Uint32 Function(Uint32, Uint32, _Handle),
      int Function(int, int, _Handle)
    >('MapVirtualKeyExW');
final _typed = _user32
    .lookupFunction<
      Int32 Function(
        Uint32,
        Uint32,
        Pointer<Uint8>,
        Pointer<Uint16>,
        Int32,
        Uint32,
        _Handle,
      ),
      int Function(int, int, Pointer<Uint8>, Pointer<Uint16>, int, int, _Handle)
    >('ToUnicodeEx');

/// The keys as Windows names them.
typedef Win32Chord = ({int modifiers, int key});

const _alt = 1, _control = 2, _shift = 4, _noRepeat = 0x4000;

final _named = {
  LogicalKeyboardKey.space: 0x20,
  LogicalKeyboardKey.enter: 0x0D,
  LogicalKeyboardKey.backspace: 0x08,
  LogicalKeyboardKey.delete: 0x2E,
  LogicalKeyboardKey.home: 0x24,
  LogicalKeyboardKey.end: 0x23,
  LogicalKeyboardKey.pageUp: 0x21,
  LogicalKeyboardKey.pageDown: 0x22,
  LogicalKeyboardKey.arrowLeft: 0x25,
  LogicalKeyboardKey.arrowUp: 0x26,
  LogicalKeyboardKey.arrowRight: 0x27,
  LogicalKeyboardKey.arrowDown: 0x28,
};

// Where the keyboard in use does not type them.
const _marks = {
  ',': 0xBC,
  '.': 0xBE,
  '/': 0xBF,
  '`': 0xC0,
  '=': 0xBB,
  '-': 0xBD,
};

/// [keys] for Windows, or null where they are not to be had: the Windows key and F12, which Windows keeps, and what types a character with AltGr,
/// which is Ctrl and Alt to Windows.
Win32Chord? win32Chord(SingleActivator keys) {
  if (keys.meta) return null;
  final label = keys.trigger.keyLabel;
  final int key;
  if (_named[keys.trigger] case final named?) {
    key = named;
  } else if (label.length > 1) {
    final function = int.tryParse(label.substring(1));
    if (!label.startsWith('F') || function == null || function == 12) {
      return null;
    }
    key = 0x6F + function;
  } else if (_marks[label] case final usual?) {
    // The low byte is the key; -1 is a character this keyboard does not type.
    final found = _keyOf(label.codeUnitAt(0), _layoutOf(0));
    key = found == -1 ? usual : found & 0xFF;
  } else {
    // A letter or a digit is its own code, whatever the keyboard types there.
    key = label.toUpperCase().codeUnitAt(0);
  }
  if (keys.control && keys.alt && _typesWithAltGr(key, shift: keys.shift)) {
    return null;
  }
  return (
    modifiers:
        (keys.control ? _control : 0) |
        (keys.alt ? _alt : 0) |
        (keys.shift ? _shift : 0),
    key: key,
  );
}

bool _typesWithAltGr(int key, {required bool shift}) {
  final count = _layouts(0, nullptr);
  return withFixed(256 + 32 + 8 * (count + 1), (memory) {
    final held = memory.cast<Uint8>();
    // VK_CONTROL, VK_MENU, VK_LCONTROL, VK_RMENU, VK_SHIFT.
    for (final each in [0x11, 0x12, 0xA2, 0xA5, if (shift) 0x10]) {
      held[each] = 0x80;
    }
    final text = Pointer<Uint16>.fromAddress(memory.address + 256);
    final layouts = Pointer<_Handle>.fromAddress(memory.address + 288);
    final filled = _layouts(count, layouts);
    for (var at = 0; at < filled; at++) {
      // 4: the keyboard's own state stays as it is.
      final length = _typed(
        key,
        _scanOf(key, 0, layouts[at]),
        held,
        text,
        16,
        4,
        layouts[at],
      );
      // Below 0 is an accent that waits for its letter.
      if (length < 0 || length > 0 && text[0] > 0x20 && text[0] != 0xA0) {
        return true;
      }
    }
    return false;
  });
}

/// What is asked of Windows, on the thread that hears of the keys. Addressable functions, since they go to another isolate. `register` answers
/// 0, or Windows' error.
typedef Win32KeyCalls = ({
  int Function(int number, int modifiers, int key) register,
  void Function(int number) unregister,
});

const Win32KeyCalls realKeyCalls = (
  register: _realRegister,
  unregister: _realUnregister,
);

int _realRegister(int number, int modifiers, int key) {
  // Found before: the finding of a function has an error of its own.
  final lastError = _lastError;
  if (_register(nullptr, number, modifiers | _noRepeat, key) != 0) return 0;
  final error = lastError();
  return error == 0 ? _unknownError : error;
}

void _realUnregister(int number) => _unregister(nullptr, number);

// ERROR_HOTKEY_ALREADY_REGISTERED. Any other refusal is of a session without a desktop, a service's or one of ssh
// (ERROR_REQUIRES_INTERACTIVE_WINDOWSTATION), or of Windows itself, and lasts.
const _alreadyTaken = 1409, _unknownError = -1;

// WM_APP and up; WM_HOTKEY.
const _askKey = 0x8000, _askFree = 0x8001, _askEnd = 0x8002, _hotKey = 0x312;

// How long one wait lasts, in milliseconds. A hot restart ends the isolate, which it hears only between two calls; no app of a person's is
// woken for that (INFINITE).
const _slice = kDebugMode ? 200 : 0xFFFFFFFF;

/// `RegisterHotKey` on a thread of its own: Windows posts a press to the thread that asked for the keys, and the app's own thread is the engine's.
///
/// The press gives the app the right to bring a window of its to the front.
final class Win32AnywhereKeys implements AnywhereSystem, Finalizable {
  Win32AnywhereKeys({this.calls = realKeyCalls});

  final Win32KeyCalls calls;

  AnywhereHost? _host;
  final _had = <String, ({int number, Win32Chord chord})>{};
  int _numbers = 0;

  int? _thread;
  Completer<void>? _ended;
  final _asked = <int, Completer<int>>{};

  /// The thread that has the keys; null while there is none.
  int? get thread => _thread;

  @override
  Future<Map<String, AnywhereKey>> set(
    List<AnywhereWish> wishes,
    AnywhereHost host,
  ) async {
    _host = host;
    final wanted = {for (final wish in wishes) wish.id: win32Chord(wish.keys)};
    for (final MapEntry(key: id, value: had) in _had.entries.toList()) {
      if (wanted[id] == had.chord) continue;
      _had.remove(id);
      _tell(_askFree, had.number, 0);
    }
    final answers = <String, AnywhereKey>{};
    for (final MapEntry(key: id, value: chord) in wanted.entries) {
      answers[id] = AnywhereKey(
        chord == null
            ? AnywhereKeyState.unusable
            : _had.containsKey(id)
            ? AnywhereKeyState.on
            : await _take(id, chord),
      );
    }
    if (_had.isEmpty) await _end();
    return answers;
  }

  Future<AnywhereKeyState> _take(String id, Win32Chord chord) async {
    if (_thread == null && !await _start()) return AnywhereKeyState.notHere;
    final number = ++_numbers;
    final answer = _asked[number] = Completer();
    if (!_tell(_askKey, number, chord.modifiers << 16 | chord.key)) {
      _asked.remove(number);
      return AnywhereKeyState.notHere;
    }
    switch (await answer.future) {
      case 0:
        _had[id] = (number: number, chord: chord);
        return AnywhereKeyState.on;
      case _alreadyTaken:
        return AnywhereKeyState.taken;
      default:
        return AnywhereKeyState.notHere;
    }
  }

  bool _tell(int message, int wParam, int lParam) => switch (_thread) {
    null => false,
    final thread => _post(thread, message, wParam, lParam) != 0,
  };

  Future<bool> _start() async {
    final answers = ReceivePort('caney keys');
    final ready = Completer<bool>();
    final ended = _ended = Completer();
    final gone = _makeEvent(nullptr, 1, 0, nullptr);
    if (gone == nullptr) {
      answers.close();
      ended.complete();
      return false;
    }
    _wakeAtEnd.attach(this, gone, detach: this);
    void release() {
      _wakeAtEnd.detach(this);
      _closeHandle(gone);
    }

    answers.listen((message) {
      switch (message) {
        case final int thread:
          _thread = thread;
          ready.complete(true);
        case (final int number, final int error):
          _asked.remove(number)?.complete(error);
        case (final int number,):
          _pressed(number);
        // The isolate ended.
        case null:
          answers.close();
          release();
          _thread = null;
          for (final asked in _asked.values) {
            asked.complete(_unknownError);
          }
          _asked.clear();
          _had.clear();
          if (!ready.isCompleted) ready.complete(false);
          ended.complete();
      }
    });
    try {
      await Isolate.spawn(
        _run,
        (answers: answers.sendPort, calls: calls, gone: gone.address),
        onExit: answers.sendPort,
        debugName: 'caney keys',
      );
    } on Object {
      answers.close();
      release();
      ended.complete();
      return false;
    }
    return ready.future;
  }

  void _pressed(int number) {
    for (final MapEntry(key: id, value: had) in _had.entries) {
      if (had.number == number) return _host?.pressed(id);
    }
  }

  Future<void> _end() async {
    if (_tell(_askEnd, 0, 0)) await _ended?.future;
  }

  @override
  Future<void> stop() {
    _had.clear();
    return _end();
  }
}

// The whole life of the thread is this one call: keys belong to the thread that asked for them, and go with it.
void _run(({SendPort answers, Win32KeyCalls calls, int gone}) given) =>
    withFixed(sizeOf<_Message>() + 8, (memory) {
      final (:answers, :calls, :gone) = given;
      final wakes = Pointer<_Handle>.fromAddress(
        memory.address + sizeOf<_Message>(),
      )..value = Pointer.fromAddress(gone);
      final message = memory.cast<_Message>();
      final had = <int>{};
      // Windows makes a thread's queue as it is first looked at, and nothing can be posted before.
      _peek(message, nullptr, 0, 0, 0);
      answers.send(_thisThread());
      for (var ended = false; !ended;) {
        while (!ended && _peek(message, nullptr, 0, 0, 1) != 0) {
          final posted = message.ref;
          final number = posted.wParam;
          switch (posted.message) {
            case _askKey:
              final chord = posted.lParam;
              final error = calls.register(number, chord >> 16, chord & 0xFFFF);
              if (error == 0) had.add(number);
              answers.send((number, error));
            case _askFree:
              if (had.remove(number)) calls.unregister(number);
            case _hotKey:
              if (!had.contains(number)) break;
              // This thread has the right to the front by the press; the window is another's.
              _allowFront(pid);
              answers.send((number,));
            case _askEnd:
              ended = true;
          }
        }
        // MWMO_INPUTAVAILABLE. WAIT_OBJECT_0 is the event.
        if (!ended) ended = _wait(1, wakes, _slice, 0x04FF, 4) == 0;
      }
      had.forEach(calls.unregister);
    });
