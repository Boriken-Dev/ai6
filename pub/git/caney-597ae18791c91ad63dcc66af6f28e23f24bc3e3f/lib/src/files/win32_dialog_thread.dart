import 'dart:ffi';
import 'dart:io' show exitCode;
import 'dart:isolate';

import 'package:flutter/foundation.dart' show debugPrint;

import 'win32_dialogs.dart';
import 'win32_files.dart'
    show
        WindowEnd,
        classNameOf,
        comAlloc,
        comFree,
        currentThreadId,
        oleInitialize,
        oleUninitialize,
        topLevelWindowOf,
        withMemory,
        withWide;

// Windows' own open, folder and save dialogs over dart:ffi, each on a thread of its own: an isolate with a single-threaded apartment.
//
// `Show` runs a message loop until the person answers. Called on the app's thread it would run inside an FFI call of the app's
// isolate, where the engine can run no Dart of it: no timer, no frame, no other window's events, and a second dialog could not be
// answered before the first. On a thread of its own the app goes on, and the dialog holds back its owner alone.

final _ole32 = DynamicLibrary.open('ole32.dll');
final _shell32 = DynamicLibrary.open('shell32.dll');
final _user32 = DynamicLibrary.open('user32.dll');
final _kernel32 = DynamicLibrary.open('kernel32.dll');

typedef _P = Pointer<Void>;

final _createInstance = _ole32
    .lookupFunction<
      Int32 Function(Pointer<Uint8>, _P, Uint32, Pointer<Uint8>, Pointer<_P>),
      int Function(Pointer<Uint8>, _P, int, Pointer<Uint8>, Pointer<_P>)
    >('CoCreateInstance');

final _itemOfName = _shell32
    .lookupFunction<
      Int32 Function(Pointer<Uint16>, _P, Pointer<Uint8>, Pointer<_P>),
      int Function(Pointer<Uint16>, _P, Pointer<Uint8>, Pointer<_P>)
    >('SHCreateItemFromParsingName');

final _createEvent = _kernel32
    .lookupFunction<
      _P Function(_P, Int32, Int32, _P),
      _P Function(_P, int, int, _P)
    >('CreateEventW');
final _setEvent = _kernel32
    .lookupFunction<Int32 Function(_P), int Function(_P)>('SetEvent');
final _waitFor = _kernel32
    .lookupFunction<Uint32 Function(_P, Uint32), int Function(_P, int)>(
      'WaitForSingleObject',
    );
final _closeHandle = _kernel32
    .lookupFunction<Int32 Function(_P), int Function(_P)>('CloseHandle');
final _currentProcess = _kernel32.lookupFunction<_P Function(), _P Function()>(
  'GetCurrentProcess',
);
final _terminateProcess = _kernel32
    .lookupFunction<Int32 Function(_P, Uint32), int Function(_P, int)>(
      'TerminateProcess',
    );

final _longPathName = _kernel32
    .lookupFunction<
      Uint32 Function(Pointer<Uint16>, Pointer<Uint16>, Uint32),
      int Function(Pointer<Uint16>, Pointer<Uint16>, int)
    >('GetLongPathNameW');

typedef _TimerProc = Void Function(_P, Uint32, UintPtr, Uint32);
final _setTimer = _user32
    .lookupFunction<
      UintPtr Function(
        _P,
        UintPtr,
        Uint32,
        Pointer<NativeFunction<_TimerProc>>,
      ),
      int Function(_P, int, int, Pointer<NativeFunction<_TimerProc>>)
    >('SetTimer');
final _killTimer = _user32
    .lookupFunction<Int32 Function(_P, UintPtr), int Function(_P, int)>(
      'KillTimer',
    );
final _peek = _user32
    .lookupFunction<
      Int32 Function(_P, _P, Uint32, Uint32, Uint32),
      int Function(_P, _P, int, int, int)
    >('PeekMessageW');
final _waitWithMessages = _user32
    .lookupFunction<
      Uint32 Function(Uint32, Pointer<_P>, Uint32, Uint32, Uint32),
      int Function(int, Pointer<_P>, int, int, int)
    >('MsgWaitForMultipleObjectsEx');
final _isWindow = _user32.lookupFunction<Int32 Function(_P), int Function(_P)>(
  'IsWindow',
);
final _isVisible = _user32.lookupFunction<Int32 Function(_P), int Function(_P)>(
  'IsWindowVisible',
);
final _getWindow = _user32
    .lookupFunction<_P Function(_P, Uint32), _P Function(_P, int)>('GetWindow');
typedef _EnumProc = Int32 Function(_P, IntPtr);
final _threadWindows = _user32
    .lookupFunction<
      Int32 Function(Uint32, Pointer<NativeFunction<_EnumProc>>, IntPtr),
      int Function(int, Pointer<NativeFunction<_EnumProc>>, int)
    >('EnumThreadWindows');
final _endDialog = _user32
    .lookupFunction<Int32 Function(_P, IntPtr), int Function(_P, int)>(
      'EndDialog',
    );
final _postMessage = _user32
    .lookupFunction<
      Int32 Function(_P, Uint32, UintPtr, IntPtr),
      int Function(_P, int, int, int)
    >('PostMessageW');
final _endMenu = _user32.lookupFunction<Int32 Function(), int Function()>(
  'EndMenu',
);

const _clsctxInproc = 1;
const _sigdnFileSysPath = 0x80058000 - 0x100000000;
const _wmTimer = 0x0113, _wmCommand = 0x0111, _pmNoRemove = 0, _pmRemove = 1;
const _qsSendMessage = 0x0040, _gwOwner = 4, _idCancel = 2, _waitObject = 0;

// How often a dialog's thread looks for a reason to close, in milliseconds.
const _tick = 50;

// How long the app's thread waits for a dialog to go as its window goes: one caught in a share that does not answer is left.
const _patience = Duration(seconds: 3);

String _textAt(Pointer<Uint16> text) {
  var length = 0;
  while (text[length] != 0) {
    length++;
  }
  return String.fromCharCodes(text.asTypedList(length));
}

// The sixteen bytes of a GUID written as `8-4-4-4-12` hexadecimal digits.
T _withGuid<T>(String guid, T Function(Pointer<Uint8> bytes) use) =>
    withMemory(16, (memory) {
      final digits = guid.replaceAll('-', '');
      const order = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
      for (var at = 0; at < 16; at++) {
        final from = order[at] * 2;
        memory[at] = int.parse(digits.substring(from, from + 2), radix: 16);
      }
      return use(memory);
    });

// Where the object's method number [slot] is: the vtables are IUnknown's three methods and then the interface's own, in the
// order of ShObjIdl_core.h.
Pointer<Void> _method(_P object, int slot) =>
    object.cast<Pointer<Pointer<Void>>>().value[slot];

void _release(_P object) => _method(object, 2)
    .cast<NativeFunction<Uint32 Function(_P)>>()
    .asFunction<int Function(_P)>()(object);

// A method that takes one pointer and answers an HRESULT.
int _withPointer(_P object, int slot, _P argument) => _method(object, slot)
    .cast<NativeFunction<Int32 Function(_P, _P)>>()
    .asFunction<int Function(_P, _P)>()(object, argument);

// A method that takes one DWORD (or HRESULT) and answers an HRESULT.
int _withNumber(_P object, int slot, int argument) => _method(object, slot)
    .cast<NativeFunction<Int32 Function(_P, Uint32)>>()
    .asFunction<int Function(_P, int)>()(object, argument);

// The interface a method gives back through its last argument, or nullptr.
_P _object(int Function(Pointer<_P> out) call) =>
    withMemory(sizeOf<_P>(), (memory) {
      final out = memory.cast<_P>();
      return call(out) < 0 ? nullptr : out.value;
    });

/// An `IFileOpenDialog` or, with [save], an `IFileSaveDialog`.
final class _Win32Dialog implements ComDialog {
  _Win32Dialog(this._dialog, {required this.save});

  final _P _dialog;
  final bool save;
  _P _owner = nullptr;

  @override
  void addOptions(int options) => withMemory(4, (memory) {
    // GetOptions, then SetOptions.
    if (_withPointer(_dialog, 10, memory.cast()) >= 0) {
      _withNumber(_dialog, 9, memory.cast<Uint32>().value | options);
    }
  });

  @override
  void setFilters(List<String> patterns) {
    // COMDLG_FILTERSPEC: a name and a pattern list. The name shown is the list itself.
    final texts = [
      for (final pattern in patterns)
        comAlloc((pattern.length + 1) * 2).cast<Uint16>()
          ..asTypedList(pattern.length + 1)
              .setAll(0, [...pattern.codeUnits, 0]),
    ];
    try {
      withMemory(patterns.length * 2 * sizeOf<_P>(), (memory) {
        final specs = memory.cast<Pointer<Uint16>>();
        for (var at = 0; at < texts.length; at++) {
          specs[2 * at] = texts[at];
          specs[2 * at + 1] = texts[at];
        }
        // SetFileTypes.
        _method(_dialog, 4)
            .cast<NativeFunction<Int32 Function(_P, Uint32, _P)>>()
            .asFunction<int Function(_P, int, _P)>()(
          _dialog,
          patterns.length,
          memory.cast(),
        );
      });
    } finally {
      for (final text in texts) {
        comFree(text.cast());
      }
    }
  }

  @override
  void setName(String name) =>
      withWide(name, (wide) => _withPointer(_dialog, 15, wide.cast()));

  // `SetFolder` with the `IShellItem` of the path; a path that names nothing has none, and the dialog chooses where it opens.
  @override
  void setFolder(String path) => withWide(path, (wide) {
    final item = _withGuid(
      '43826D1E-E718-42EE-BC55-A1E261C37BFE',
      (iid) => _object((out) => _itemOfName(wide, nullptr, iid, out)),
    );
    if (item == nullptr) return;
    _withPointer(_dialog, 12, item);
    _release(item);
  });

  @override
  void setDefaultExtension(String extension) =>
      withWide(extension, (wide) => _withPointer(_dialog, 22, wide.cast()));

  @override
  int show(int owner) {
    _owner = Pointer.fromAddress(owner);
    return _withPointer(_dialog, 3, _owner);
  }

  // `IShellItem::GetDisplayName`: its path in the file system.
  String? _pathOf(_P item) => withMemory(sizeOf<_P>(), (memory) {
    final out = memory.cast<Pointer<Uint16>>();
    final result =
        _method(item, 5)
            .cast<NativeFunction<Int32 Function(_P, Int32, Pointer<_P>)>>()
            .asFunction<int Function(_P, int, Pointer<_P>)>()(
          item,
          _sigdnFileSysPath,
          memory.cast(),
        );
    if (result < 0) return null;
    final path = _textAt(out.value);
    comFree(out.value.cast());
    return path;
  });

  @override
  List<String>? results() {
    if (save) {
      // GetResult.
      final item = _object((out) => _withPointer(_dialog, 20, out.cast()));
      if (item == nullptr) return null;
      final path = _pathOf(item);
      _release(item);
      return path == null ? null : [path];
    }
    // GetResults, an IShellItemArray; its GetCount and GetItemAt.
    final array = _object((out) => _withPointer(_dialog, 27, out.cast()));
    if (array == nullptr) return null;
    try {
      final count = withMemory(4, (memory) {
        return _withPointer(array, 7, memory.cast()) < 0
            ? 0
            : memory.cast<Uint32>().value;
      });
      final paths = <String>[];
      for (var at = 0; at < count; at++) {
        final item = _object(
          (out) => _method(array, 8)
              .cast<NativeFunction<Int32 Function(_P, Uint32, Pointer<_P>)>>()
              .asFunction<int Function(_P, int, Pointer<_P>)>()(array, at, out),
        );
        if (item == nullptr) return null;
        final path = _pathOf(item);
        _release(item);
        if (path == null) return null;
        paths.add(path);
      }
      return paths;
    } finally {
      _release(array);
    }
  }

  // The dialog's window, by `IOleWindow::GetWindow`; nullptr before it has one.
  _P _window() => _withGuid('00000114-0000-0000-C000-000000000046', (iid) {
    final asked = _object(
      (out) =>
          _method(_dialog, 0)
              .cast<
                NativeFunction<Int32 Function(_P, Pointer<Uint8>, Pointer<_P>)>
              >()
              .asFunction<int Function(_P, Pointer<Uint8>, Pointer<_P>)>()(
            _dialog,
            iid,
            out,
          ),
    );
    if (asked == nullptr) return nullptr;
    final window = _object((out) => _withPointer(asked, 3, out.cast()));
    _release(asked);
    return window;
  });

  // The prompts the dialog has open over itself (to write over a file, that a name names no file): dialogs of this thread that
  // another window than the app's owns.
  void _endPrompts(_P dialog) {
    final prompts = <_P>[];
    int found(_P window, int data) {
      final owner = _getWindow(window, _gwOwner);
      if (window != dialog &&
          owner != nullptr &&
          owner != _owner &&
          _isVisible(window) != 0) {
        final isDialog = withMemory(32, (memory) {
          final name = memory.cast<Uint16>();
          final length = classNameOf(window, name, 16);
          return String.fromCharCodes(name.asTypedList(length)) == '#32770';
        });
        if (isDialog) prompts.add(window);
      }
      return 1;
    }

    final each = NativeCallable<_EnumProc>.isolateLocal(
      found,
      exceptionalReturn: 0,
    );
    _threadWindows(currentThreadId(), each.nativeFunction, 0);
    each.close();
    for (final prompt in prompts) {
      _endDialog(prompt, _idCancel);
    }
  }

  // `IFileDialog::Close` answers S_OK and closes nothing unless one of the dialog's own events calls it: the dialog is told as
  // by its Cancel button instead.
  @override
  void close() {
    final window = _window();
    if (window == nullptr) return;
    _endMenu();
    _endPrompts(window);
    _postMessage(window, _wmCommand, _idCancel, 0);
  }

  @override
  void release() => _release(_dialog);
}

final class _Win32DialogThread implements DialogThreadCalls {
  _Win32DialogThread(this._cancel);

  final _P _cancel;

  @override
  int initialize() => oleInitialize(nullptr);

  @override
  void uninitialize() => oleUninitialize();

  @override
  ({ComDialog? dialog, int result}) create({required bool save}) {
    var result = 0;
    final dialog = _object(
      (out) => _withGuid(
        save
            ? 'C0B4E2F3-BA21-4773-8DBA-335EC946EB8B'
            : 'DC1C5A9C-E88A-4DDE-A5A1-60F82A20AEF7',
        (clsid) => _withGuid(
          save
              ? '84BCCD23-5FDE-4CDB-AEA4-AF64B83D78AB'
              : 'D57C7288-D4AD-4768-BE02-9D969532D960',
          (iid) =>
              result = _createInstance(clsid, nullptr, _clsctxInproc, iid, out),
        ),
      ),
    );
    return (
      dialog: dialog == nullptr ? null : _Win32Dialog(dialog, save: save),
      result: result,
    );
  }

  // A thread timer: the dialog's message loop dispatches it, and a prompt's over it.
  @override
  void Function() every(void Function() tick) {
    final procedure = NativeCallable<_TimerProc>.isolateLocal(
      (_P window, int message, int id, int time) => tick(),
    );
    final timer = _setTimer(nullptr, 0, _tick, procedure.nativeFunction);
    if (timer == 0) {
      procedure.close();
      throw StateError('No timer for the dialog.');
    }
    return () {
      _killTimer(nullptr, timer);
      // A tick posted already would call what is closed: taken off the queue first. -1: messages of the thread alone.
      withMemory(64, (message) {
        while (_peek(
              message.cast(),
              Pointer.fromAddress(-1),
              _wmTimer,
              _wmTimer,
              _pmRemove,
            ) !=
            0) {}
      });
      procedure.close();
    };
  }

  @override
  bool isWindow(int window) => _isWindow(Pointer.fromAddress(window)) != 0;

  @override
  String? longPath(String path) => withWide(path, (wide) {
    // 32767 characters: the longest a path can be.
    const room = 32768;
    return withMemory(room * 2, (memory) {
      final long = memory.cast<Uint16>();
      final length = _longPathName(wide, long, room);
      return length == 0 || length >= room ? null : _textAt(long);
    });
  });

  @override
  bool get cancelled => _waitFor(_cancel, 0) == _waitObject;
}

/// What the dialog's thread is started with: the events by their handles.
typedef _Request = ({
  DialogAsk ask,
  int owner,
  int cancel,
  int started,
  int done,
});

DialogOutcome _onThread(_Request request) {
  _setEvent(Pointer.fromAddress(request.started));
  try {
    return runDialog(
      _Win32DialogThread(Pointer.fromAddress(request.cancel)),
      request.ask,
      request.owner,
    );
  } finally {
    // After this the thread touches no window.
    _setEvent(Pointer.fromAddress(request.done));
  }
}

// Apart, so that the closure sent to the new isolate holds the request alone.
Future<DialogOutcome> _spawn(_Request request) =>
    Isolate.run(() => _onThread(request), debugName: 'caney file dialog');

final class _Running implements RunningDialog {
  _Running(DialogAsk ask, int owner) {
    // Manual-reset events, not set.
    _P event() {
      final handle = _createEvent(nullptr, 1, 0, nullptr);
      if (handle == nullptr) throw StateError('No event for the dialog.');
      return handle;
    }

    _cancel = event();
    _started = event();
    _done = event();
    outcome = _spawn((
      ask: ask,
      owner: owner,
      cancel: _cancel.address,
      started: _started.address,
      done: _done.address,
    )).whenComplete(_end);
  }

  late final _P _cancel, _started, _done;
  bool _over = false, _givenUp = false;

  @override
  late final Future<DialogOutcome> outcome;

  void _end() {
    _over = true;
    _closeHandle(_cancel);
    _closeHandle(_started);
    _closeHandle(_done);
  }

  @override
  void cancel() {
    if (!_over) _setEvent(_cancel);
  }

  @override
  bool cancelNow({bool again = false}) {
    if (_over) return true;
    _setEvent(_cancel);
    // A thread that has not begun shows nothing: it finds the event set. It could not begin while this one waits.
    if (_waitFor(_started, 0) != _waitObject) return true;
    // One that has answered is not waited for, though Dart has not heard it yet.
    if (_waitFor(_done, 0) == _waitObject) return true;
    // One that was given up on is not waited for again as the next window goes.
    if (_givenUp && !again) return false;
    // The dialog sends messages to its owner as it goes, to this thread: they are taken while it is waited for.
    final since = Stopwatch()..start();
    final gone = withMemory(64 + sizeOf<_P>(), (memory) {
      final done = Pointer<_P>.fromAddress(memory.address + 64)..value = _done;
      while (since.elapsed < _patience) {
        if (_waitWithMessages(1, done, 100, _qsSendMessage, 0) == _waitObject) {
          return true;
        }
        _peek(
          memory.cast(),
          nullptr,
          0,
          0,
          _pmNoRemove | (_qsSendMessage << 16),
        );
      }
      return false;
    });
    _givenUp = !gone;
    return gone;
  }
}

/// [DialogHost] over Windows and Flutter's windows.
final class Win32DialogHost implements DialogHost {
  @override
  int windowOf(int viewId) => topLevelWindowOf(viewId);

  @override
  void Function() watchEnd(int window, void Function() ending) =>
      WindowEnd(window, ending).stop;

  @override
  RunningDialog start(DialogAsk ask, int owner) => _Running(ask, owner);

  @override
  void endProcess() {
    debugPrint('caney: a file dialog does not close; the process is ended');
    // Not `exit`, which runs every library's clean-up with a thread still stuck inside one: that can wait for a lock the thread holds.
    _terminateProcess(_currentProcess(), exitCode);
  }
}
