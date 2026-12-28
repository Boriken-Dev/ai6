import 'dart:async' show scheduleMicrotask;
import 'dart:ffi';
import 'dart:ui' show Offset, PlatformDispatcher;

import 'package:flutter/foundation.dart';

import 'clipboard.dart';
import 'desktop_hub.dart';
import 'hdrop.dart';
import 'win32_clipboard.dart' show WholeClipboardCalls;
import 'win32_formats.dart' show pngFormatName;

// Drops and pastes on Windows through dart:ffi, with no plug-in. OLE calls a drop target on the thread that registered it, from the
// window's message loop; where Flutter runs Dart on that thread (its default on Windows), the target's functions are Dart callables
// of this isolate. The hub refuses a window of another thread before anything is registered.

final _ole32 = DynamicLibrary.open('ole32.dll');
final _user32 = DynamicLibrary.open('user32.dll');
final _kernel32 = DynamicLibrary.open('kernel32.dll');

typedef _Handle = Pointer<Void>;

final comAlloc = _ole32
    .lookupFunction<_Handle Function(IntPtr), _Handle Function(int)>(
      'CoTaskMemAlloc',
    );
final comFree = _ole32
    .lookupFunction<Void Function(_Handle), void Function(_Handle)>(
      'CoTaskMemFree',
    );
final oleInitialize = _ole32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'OleInitialize',
    );
final oleUninitialize = _ole32.lookupFunction<Void Function(), void Function()>(
  'OleUninitialize',
);
final _registerDragDrop = _ole32
    .lookupFunction<
      Int32 Function(_Handle, _Handle),
      int Function(_Handle, _Handle)
    >('RegisterDragDrop');
final _revokeDragDrop = _ole32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'RevokeDragDrop',
    );
final _releaseStgMedium = _ole32
    .lookupFunction<
      Void Function(Pointer<_StgMedium>),
      void Function(Pointer<_StgMedium>)
    >('ReleaseStgMedium');

final currentThreadId = _kernel32
    .lookupFunction<Uint32 Function(), int Function()>('GetCurrentThreadId');
final _globalLock = _kernel32
    .lookupFunction<
      Pointer<Uint8> Function(_Handle),
      Pointer<Uint8> Function(_Handle)
    >('GlobalLock');
final _globalUnlock = _kernel32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'GlobalUnlock',
    );
final _globalSize = _kernel32
    .lookupFunction<IntPtr Function(_Handle), int Function(_Handle)>(
      'GlobalSize',
    );
final _sleep = _kernel32
    .lookupFunction<Void Function(Uint32), void Function(int)>('Sleep');
final _multiByteToWide = _kernel32
    .lookupFunction<
      Int32 Function(
        Uint32,
        Uint32,
        Pointer<Uint8>,
        Int32,
        Pointer<Uint16>,
        Int32,
      ),
      int Function(int, int, Pointer<Uint8>, int, Pointer<Uint16>, int)
    >('MultiByteToWideChar');

final _windowThread = _user32
    .lookupFunction<
      Uint32 Function(_Handle, Pointer<Uint32>),
      int Function(_Handle, Pointer<Uint32>)
    >('GetWindowThreadProcessId');
final _findWindowEx = _user32
    .lookupFunction<
      _Handle Function(_Handle, _Handle, Pointer<Uint16>, Pointer<Uint16>),
      _Handle Function(_Handle, _Handle, Pointer<Uint16>, Pointer<Uint16>)
    >('FindWindowExW');
final _ancestor = _user32
    .lookupFunction<
      _Handle Function(_Handle, Uint32),
      _Handle Function(_Handle, int)
    >('GetAncestor');
final classNameOf = _user32
    .lookupFunction<
      Int32 Function(_Handle, Pointer<Uint16>, Int32),
      int Function(_Handle, Pointer<Uint16>, int)
    >('GetClassNameW');
final _setProcedure = _user32
    .lookupFunction<
      _Handle Function(_Handle, Int32, _Handle),
      _Handle Function(_Handle, int, _Handle)
    >('SetWindowLongPtrW');
final _getProp = _user32
    .lookupFunction<
      _Handle Function(_Handle, Pointer<Uint16>),
      _Handle Function(_Handle, Pointer<Uint16>)
    >('GetPropW');
final _setProp = _user32
    .lookupFunction<
      Int32 Function(_Handle, Pointer<Uint16>, _Handle),
      int Function(_Handle, Pointer<Uint16>, _Handle)
    >('SetPropW');
final _removeProp = _user32
    .lookupFunction<
      _Handle Function(_Handle, Pointer<Uint16>),
      _Handle Function(_Handle, Pointer<Uint16>)
    >('RemovePropW');
final _clientToScreen = _user32
    .lookupFunction<
      Int32 Function(_Handle, Pointer<_PointL>),
      int Function(_Handle, Pointer<_PointL>)
    >('ClientToScreen');
final _dpiForWindow = _user32
    .lookupFunction<Uint32 Function(_Handle), int Function(_Handle)>(
      'GetDpiForWindow',
    );
final _openClipboard = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'OpenClipboard',
    );

/// Whether the thread of [window] takes a message (`WM_NULL`) within half a second.
bool windowAnswers(int window) => withMemory(
  8,
  (answer) =>
      _sendWithin(
        _Handle.fromAddress(window),
        0,
        0,
        0,
        2,
        500,
        answer.cast(),
      ) !=
      0,
);

// 2, SMTO_ABORTIFHUNG: at once for one Windows takes for hung already.
final _sendWithin = _user32
    .lookupFunction<
      IntPtr Function(
        _Handle,
        Uint32,
        UintPtr,
        IntPtr,
        Uint32,
        Uint32,
        Pointer<UintPtr>,
      ),
      int Function(_Handle, int, int, int, int, int, Pointer<UintPtr>)
    >('SendMessageTimeoutW');
final _clipboardSequence = _user32
    .lookupFunction<Uint32 Function(), int Function()>(
      'GetClipboardSequenceNumber',
    );
final _closeClipboard = _user32
    .lookupFunction<Int32 Function(), int Function()>('CloseClipboard');
final _emptyClipboard = _user32
    .lookupFunction<Int32 Function(), int Function()>('EmptyClipboard');
final _clipboardData = _user32
    .lookupFunction<_Handle Function(Uint32), _Handle Function(int)>(
      'GetClipboardData',
    );
final _formatAvailable = _user32
    .lookupFunction<Int32 Function(Uint32), int Function(int)>(
      'IsClipboardFormatAvailable',
    );
final _clipboardOwner = _user32
    .lookupFunction<_Handle Function(), _Handle Function()>(
      'GetClipboardOwner',
    );
final _activeWindow = _user32
    .lookupFunction<_Handle Function(), _Handle Function()>('GetActiveWindow');
final _thisProcess = _kernel32
    .lookupFunction<Uint32 Function(), int Function()>('GetCurrentProcessId');
final _registerFormat = _user32
    .lookupFunction<
      Uint32 Function(Pointer<Uint16>),
      int Function(Pointer<Uint16>)
    >('RegisterClipboardFormatW');

/// A hook procedure. Of `WH_CALLWNDPROC`: the code, whether the message was sent by this thread, and its `CWPSTRUCT`.
typedef SentMessageHook = IntPtr Function(Int32, UintPtr, Pointer<Void>);
final _setHook = _user32
    .lookupFunction<
      _Handle Function(
        Int32,
        Pointer<NativeFunction<SentMessageHook>>,
        _Handle,
        Uint32,
      ),
      _Handle Function(
        int,
        Pointer<NativeFunction<SentMessageHook>>,
        _Handle,
        int,
      )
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

// UnhookWindowsHookEx run with the hook when the isolate ends (a hot restart), so the hook never calls code that is gone. It returns
// a BOOL where a finalizer returns nothing: the value is left in a register and never read.
final _unhookAtEnd = NativeFinalizer(
  _user32.lookup<NativeFinalizerFunction>('UnhookWindowsHookEx'),
);

// The engine's own export that Flutter's windowing uses: the top-level window of a view. Absent in a test host or another embedder.
final _HandleOfView? _topLevelOf = () {
  try {
    return DynamicLibrary.open('flutter_windows.dll')
        .lookupFunction<_Handle Function(Int64, Int64), _HandleOfView>(
          'InternalFlutterWindows_WindowManager_GetTopLevelWindowHandle',
        );
  } on ArgumentError {
    return null;
  }
}();
typedef _HandleOfView = _Handle Function(int engine, int view);

/// The top-level window the view [viewId] is drawn in; 0 when it has none.
int topLevelWindowOf(int viewId) {
  final engine = PlatformDispatcher.instance.engineId;
  final topLevelOf = _topLevelOf;
  if (engine == null || topLevelOf == null) return 0;
  return topLevelOf(engine, viewId).address;
}

typedef _Destroyed = Void Function(_Handle registrar);

/// Has the engine of this app call [ending] as it ends, by what its public C API gives a plug-in to be told by. Nothing where the engine
/// is not Windows' own.
void onEngineEnd(void Function() ending) {
  final engine = PlatformDispatcher.instance.engineId;
  if (engine == null) return;
  try {
    final flutter = DynamicLibrary.open('flutter_windows.dll');
    final registrarOf = flutter
        .lookupFunction<
          _Handle Function(IntPtr, _Handle),
          _Handle Function(int, _Handle)
        >('FlutterDesktopEngineGetPluginRegistrar');
    final whenDestroyed = flutter
        .lookupFunction<
          Void Function(_Handle, Pointer<NativeFunction<_Destroyed>>),
          void Function(_Handle, Pointer<NativeFunction<_Destroyed>>)
        >('FlutterDesktopPluginRegistrarSetDestructionHandler');
    // Never closed: the engine keeps it. The name asked for is not read, one registrar serves every plug-in.
    final told = NativeCallable<_Destroyed>.isolateLocal((_Handle _) {
      try {
        ending();
      } catch (error, stack) {
        _report(error, stack, 'while the engine ended');
      }
    });
    whenDestroyed(registrarOf(engine, nullptr), told.nativeFunction);
  } on ArgumentError catch (error, stack) {
    _report(error, stack, 'while asking to be told of the engine\'s end');
  }
}

const _oleTargetProperty = 'OleDropTargetInterface';
const _sOk = 0;
const _eNoInterface = 0x80004002 - 0x100000000;
const _eUnexpected = 0x8000FFFF - 0x100000000;
const _wmDestroy = 0x0002;
const _whCallWndProc = 4, _whCbt = 5, _hcbtDestroy = 4;
const _gaRoot = 2, _gwlpWndProc = -4;
const _tymedHglobal = 1;
const _dvaspectContent = 1;

final class _PointL extends Struct {
  @Int32()
  external int x;
  @Int32()
  external int y;
}

final class _FormatEtc extends Struct {
  @Uint16()
  external int format;
  external _Handle device;
  @Uint32()
  external int aspect;
  @Int32()
  external int index;
  @Uint32()
  external int tymed;
}

// CWPSTRUCT: a message sent to a window of the thread, as a WH_CALLWNDPROC hook sees it.
final class _CallMessage extends Struct {
  @IntPtr()
  external int lParam;
  @UintPtr()
  external int wParam;
  @Uint32()
  external int message;
  external _Handle window;
}

final class _StgMedium extends Struct {
  @Uint32()
  external int tymed;
  external _Handle handle;
  external _Handle release;
}

// A COM object of this file: its vtable, and the key of its Dart side in [_targets]; 0 names none.
final class _Object extends Struct {
  external Pointer<_Handle> vtable;
  @Int64()
  external int key;
}

T withMemory<T>(int bytes, T Function(Pointer<Uint8> memory) use) {
  final memory = comAlloc(bytes).cast<Uint8>();
  if (memory == nullptr) throw StateError('Out of memory.');
  try {
    memory.asTypedList(bytes).fillRange(0, bytes, 0);
    return use(memory);
  } finally {
    comFree(memory.cast());
  }
}

T withWide<T>(String text, T Function(Pointer<Uint16> wide) use) =>
    withMemory((text.length + 1) * 2, (memory) {
      memory.cast<Uint16>().asTypedList(text.length).setAll(0, text.codeUnits);
      return use(memory.cast());
    });

// The bytes of a global memory handle, copied.
Uint8List? _globalBytes(_Handle handle) {
  if (handle == nullptr) return null;
  final size = _globalSize(handle);
  final at = _globalLock(handle);
  if (at == nullptr) return null;
  try {
    return Uint8List.fromList(at.asTypedList(size));
  } finally {
    _globalUnlock(handle);
  }
}

// Narrow names of a CF_HDROP block, in the system's code page.
String _narrow(Uint8List bytes) => withMemory(bytes.length + 1, (input) {
  input.asTypedList(bytes.length).setAll(0, bytes);
  return withMemory((bytes.length + 1) * 2, (output) {
    final count = _multiByteToWide(
      0,
      0,
      input,
      bytes.length,
      output.cast(),
      bytes.length + 1,
    );
    return String.fromCharCodes(output.cast<Uint16>().asTypedList(count));
  });
});

const _iidUnknown = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const _iidDropTarget = [
  0x22,
  0x01,
  0,
  0,
  0,
  0,
  0,
  0,
  0xC0,
  0,
  0,
  0,
  0,
  0,
  0,
  0x46,
];

bool _isIid(Pointer<Uint8> iid, List<int> expected) {
  for (var at = 0; at < 16; at++) {
    if (iid[at] != expected[at]) return false;
  }
  return true;
}

void _report(Object error, StackTrace stack, String what) {
  FlutterError.reportError(
    FlutterErrorDetails(
      exception: error,
      stack: stack,
      library: 'caney',
      context: ErrorDescription(what),
    ),
  );
}

/// A drag's `IDataObject`, valid while OLE's call lasts.
final class _ComData implements DropData {
  _ComData(this._object);

  final _Handle _object;

  T _call<T>(int slot, T Function(Pointer<Void> function) use) {
    final vtable = _object.cast<Pointer<Pointer<Void>>>().value;
    return use(vtable[slot]);
  }

  void _format(Pointer<_FormatEtc> format) => format.ref
    ..format = cfHdrop
    ..device = nullptr
    ..aspect = _dvaspectContent
    ..index = -1
    ..tymed = _tymedHglobal;

  @override
  late final bool hasFiles =
      _object != nullptr &&
      withMemory(sizeOf<_FormatEtc>(), (memory) {
        final format = memory.cast<_FormatEtc>();
        _format(format);
        final query = _call(
          5,
          (f) => f
              .cast<
                NativeFunction<Int32 Function(_Handle, Pointer<_FormatEtc>)>
              >()
              .asFunction<int Function(_Handle, Pointer<_FormatEtc>)>(),
        );
        return query(_object, format) == _sOk;
      });

  @override
  late final List<String> paths = !hasFiles
      ? const []
      : withMemory(sizeOf<_FormatEtc>() + sizeOf<_StgMedium>(), (memory) {
          final format = memory.cast<_FormatEtc>();
          final medium = Pointer<_StgMedium>.fromAddress(
            memory.address + sizeOf<_FormatEtc>(),
          );
          _format(format);
          final get = _call(
            3,
            (f) => f
                .cast<
                  NativeFunction<
                    Int32 Function(
                      _Handle,
                      Pointer<_FormatEtc>,
                      Pointer<_StgMedium>,
                    )
                  >
                >()
                .asFunction<
                  int Function(
                    _Handle,
                    Pointer<_FormatEtc>,
                    Pointer<_StgMedium>,
                  )
                >(),
          );
          if (get(_object, format, medium) != _sOk) return const <String>[];
          try {
            if (medium.ref.tymed != _tymedHglobal) return const <String>[];
            final block = _globalBytes(medium.ref.handle);
            return block == null
                ? const <String>[]
                : dropFilesOf(block, narrow: _narrow);
          } finally {
            _releaseStgMedium(medium);
          }
        });
}

final class _Target {
  _Target(this.sink, this.object, this.ole);

  final DropSink sink;
  final Pointer<_Object> object;
  final OleCalls ole;
  int refs = 1;
}

final _targets = <int, _Target>{};
var _nextKey = 1;

int _addRef(Pointer<_Object> self) {
  final target = _targets[self.ref.key];
  if (target == null) return 0;
  return ++target.refs;
}

// The object is freed with its last reference: OLE does not call it after that.
int _release(Pointer<_Object> self) {
  final key = self.ref.key;
  final target = _targets[key];
  if (target == null) return 0;
  final refs = --target.refs;
  if (refs == 0) {
    _targets.remove(key);
    target.ole.free(target.object.cast());
  }
  return refs;
}

int _queryInterface(
  Pointer<_Object> self,
  Pointer<Uint8> iid,
  Pointer<_Handle> out,
) {
  if (_isIid(iid, _iidUnknown) || _isIid(iid, _iidDropTarget)) {
    out.value = self.cast();
    _addRef(self);
    return _sOk;
  }
  out.value = nullptr;
  return _eNoInterface;
}

// One of the drag methods: the effect it chose, within what the source allows, or an error code for an exception.
int _drag(
  Pointer<_Object> self,
  Pointer<Uint32> effect,
  int Function(DropSink sink, int allowed) call,
) {
  final allowed = effect.value;
  effect.value = dropEffectNone;
  final target = _targets[self.ref.key];
  if (target == null) return _sOk;
  try {
    effect.value = call(target.sink, allowed) & allowed;
    return _sOk;
  } catch (error, stack) {
    _report(error, stack, 'while answering a drag of files');
    return _eUnexpected;
  }
}

int _dragEnter(
  Pointer<_Object> self,
  _Handle data,
  int keys,
  _PointL point,
  Pointer<Uint32> effect,
) => _drag(
  self,
  effect,
  (sink, allowed) => sink.enter(_ComData(data), point.x, point.y, allowed),
);

int _dragOver(
  Pointer<_Object> self,
  int keys,
  _PointL point,
  Pointer<Uint32> effect,
) => _drag(
  self,
  effect,
  (sink, allowed) => sink.over(point.x, point.y, allowed),
);

int _dragLeave(Pointer<_Object> self) {
  try {
    _targets[self.ref.key]?.sink.leave();
    return _sOk;
  } catch (error, stack) {
    _report(error, stack, 'while answering a drag of files');
    return _eUnexpected;
  }
}

int _drop(
  Pointer<_Object> self,
  _Handle data,
  int keys,
  _PointL point,
  Pointer<Uint32> effect,
) => _drag(
  self,
  effect,
  (sink, allowed) => sink.drop(_ComData(data), point.x, point.y, allowed),
);

typedef _DragN = Int32 Function(
  Pointer<_Object>,
  _Handle,
  Uint32,
  _PointL,
  Pointer<Uint32>,
);

// One vtable for every target, made once and kept for the isolate's life: its callables are never closed under a call.
Pointer<_Handle>? _vtableMemory;
Pointer<_Handle> _vtableOf(OleCalls ole) => _vtableMemory ??= () {
  final callables = <NativeCallable<Function>>[
    NativeCallable<
      Int32 Function(Pointer<_Object>, Pointer<Uint8>, Pointer<_Handle>)
    >.isolateLocal(_queryInterface, exceptionalReturn: _eUnexpected),
    NativeCallable<Uint32 Function(Pointer<_Object>)>.isolateLocal(
      _addRef,
      exceptionalReturn: 0,
    ),
    NativeCallable<Uint32 Function(Pointer<_Object>)>.isolateLocal(
      _release,
      exceptionalReturn: 0,
    ),
    NativeCallable<_DragN>.isolateLocal(
      _dragEnter,
      exceptionalReturn: _eUnexpected,
    ),
    NativeCallable<
      Int32 Function(Pointer<_Object>, Uint32, _PointL, Pointer<Uint32>)
    >.isolateLocal(_dragOver, exceptionalReturn: _eUnexpected),
    NativeCallable<Int32 Function(Pointer<_Object>)>.isolateLocal(
      _dragLeave,
      exceptionalReturn: _eUnexpected,
    ),
    NativeCallable<_DragN>.isolateLocal(_drop, exceptionalReturn: _eUnexpected),
  ];
  final vtable = ole
      .allocate(callables.length * sizeOf<_Handle>())
      .cast<_Handle>();
  for (var at = 0; at < callables.length; at++) {
    vtable[at] = callables[at].nativeFunction.cast();
  }
  return vtable;
}();

/// The window property that holds the address of caney's drop target on a window, beside OLE's own.
const caneyTargetProperty = 'CaneyDropTarget';

/// The calls a drop target's registration makes: OLE, the window's properties, the hook and the memory of the COM object. One
/// implementation over `dart:ffi`; a stand-in in tests.
abstract interface class OleCalls {
  Pointer<Void> allocate(int bytes);
  void free(Pointer<Void> memory);

  /// `OleInitialize`: the HRESULT.
  int initialize();
  void uninitialize();

  /// `RegisterDragDrop`: the HRESULT.
  int register(int window, Pointer<Void> target);

  /// `RevokeDragDrop`: OLE lets go of the target, calling its `Release`.
  void revoke(int window);

  /// `GetPropW`: nullptr when there is none.
  Pointer<Void> property(int window, String name);
  void setProperty(int window, String name, Pointer<Void> value);
  void removeProperty(int window, String name);

  /// The view's own window (`FLUTTERVIEW`) under [window], or [window] where there is none.
  int viewWindow(int window);

  /// A `WH_CALLWNDPROC` hook of this thread, let go when the isolate ends if [unhook] was not called first.
  Pointer<Void> hook(Pointer<NativeFunction<SentMessageHook>> procedure);
  void unhook(Pointer<Void> hook);
}

/// [OleCalls] over `dart:ffi`.
final class Win32OleCalls implements OleCalls, Finalizable {
  @override
  Pointer<Void> allocate(int bytes) => comAlloc(bytes);

  @override
  void free(Pointer<Void> memory) => comFree(memory);

  @override
  int initialize() => oleInitialize(nullptr);

  @override
  void uninitialize() => oleUninitialize();

  @override
  int register(int window, Pointer<Void> target) =>
      _registerDragDrop(Pointer.fromAddress(window), target);

  @override
  void revoke(int window) => _revokeDragDrop(Pointer.fromAddress(window));

  @override
  Pointer<Void> property(int window, String name) =>
      withWide(name, (wide) => _getProp(Pointer.fromAddress(window), wide));

  @override
  void setProperty(int window, String name, Pointer<Void> value) => withWide(
    name,
    (wide) => _setProp(Pointer.fromAddress(window), wide, value),
  );

  @override
  void removeProperty(int window, String name) =>
      withWide(name, (wide) => _removeProp(Pointer.fromAddress(window), wide));

  @override
  int viewWindow(int window) {
    final child = withWide(
      'FLUTTERVIEW',
      (name) =>
          _findWindowEx(Pointer.fromAddress(window), nullptr, name, nullptr),
    );
    return child == nullptr ? window : child.address;
  }

  @override
  Pointer<Void> hook(Pointer<NativeFunction<SentMessageHook>> procedure) {
    final hook = _setHook(
      _whCallWndProc,
      procedure,
      nullptr,
      currentThreadId(),
    );
    if (hook != nullptr) _unhookAtEnd.attach(this, hook, detach: this);
    return hook;
  }

  @override
  void unhook(Pointer<Void> hook) {
    _unhookAtEnd.detach(this);
    _unhook(hook);
  }
}

/// Whether [window] is of the thread this is called on.
bool isWindowThread(int window) =>
    _windowThread(Pointer.fromAddress(window), nullptr) == currentThreadId();

/// The drop targets of the windows, over OLE.
///
/// A target outlives a hot restart, whose isolate ends with OLE holding it: the next isolate finds it by [caneyTargetProperty],
/// points it at its own code and lets it go before registering its own. One that is not caney's is never touched.
final class Win32DropSystem implements DropSystem {
  Win32DropSystem({OleCalls? ole}) : ole = ole ?? Win32OleCalls();

  final OleCalls ole;
  final _registered = <int, _Target>{};

  // A hook on this thread's sent messages sees WM_DESTROY before the window's procedure does, and returns before it runs: the
  // runner's own window shuts the engine down in that procedure, which must not happen under a Dart call. It is there while a
  // target is.
  late final _hookProc = NativeCallable<SentMessageHook>.isolateLocal(
    _sent,
    exceptionalReturn: 0,
  );
  _Handle _hook = nullptr;

  // A window going: its target is let go before the window is, and the hub told.
  int _sent(int code, int wParam, Pointer<Void> message) {
    final sent = message.cast<_CallMessage>();
    if (code >= 0 && sent.ref.message == _wmDestroy) {
      final window = sent.ref.window.address;
      final target = _registered[window];
      if (target != null) {
        try {
          revoke(window);
          target.sink.closing();
        } catch (error, stack) {
          _report(
            error,
            stack,
            'while a window with a drop target was destroyed',
          );
        }
      }
    }
    return _nextHook(nullptr, code, wParam, message);
  }

  @override
  int windowOf(int viewId) => topLevelWindowOf(viewId);

  @override
  bool onWindowThread(int window) => isWindowThread(window);

  @override
  int register(int window, DropSink sink) {
    // A target on the view's own window (a plug-in's) is what OLE would find first.
    final view = ole.viewWindow(window);
    if (view != window && ole.property(view, _oleTargetProperty) != nullptr) {
      return dragDropAlreadyRegistered;
    }
    final initialized = ole.initialize();
    if (initialized < 0) return initialized;
    final object = ole.allocate(sizeOf<_Object>()).cast<_Object>();
    if (object == nullptr) {
      ole.uninitialize();
      throw StateError('Out of memory.');
    }
    final key = _nextKey++;
    object.ref
      ..vtable = _vtableOf(ole)
      ..key = key;
    final target = _Target(sink, object, ole);
    _targets[key] = target;
    var result = ole.register(window, object.cast());
    if (result == dragDropAlreadyRegistered && _takeOver(window)) {
      result = ole.register(window, object.cast());
    }
    if (result < 0) {
      _release(object);
      ole.uninitialize();
      return result;
    }
    ole.setProperty(window, caneyTargetProperty, object.cast());
    _registered[window] = target;
    if (_hook == nullptr) _hook = ole.hook(_hookProc.nativeFunction);
    return result;
  }

  // Lets go of the target an earlier isolate registered on [window] and left with OLE: false when the window's target is not one.
  // Its vtable is this isolate's and its key names no target, so the Release calls of RevokeDragDrop meet live code and do nothing;
  // then it is freed, and that isolate's OleInitialize balanced.
  bool _takeOver(int window) {
    final earlier = ole.property(window, caneyTargetProperty);
    if (earlier == nullptr ||
        ole.property(window, _oleTargetProperty) != earlier ||
        _registered.containsKey(window)) {
      return false;
    }
    earlier.cast<_Object>().ref
      ..vtable = _vtableOf(ole)
      ..key = 0;
    ole.revoke(window);
    ole.removeProperty(window, caneyTargetProperty);
    ole.free(earlier);
    ole.uninitialize();
    return true;
  }

  @override
  String failure(int result) =>
      'RegisterDragDrop failed with 0x${(result & 0xFFFFFFFF).toRadixString(16)}';

  @override
  void revoke(int window) {
    final target = _registered.remove(window);
    if (target == null) return;
    ole.revoke(window);
    ole.removeProperty(window, caneyTargetProperty);
    _release(target.object);
    ole.uninitialize();
    if (_registered.isEmpty && _hook != nullptr) {
      ole.unhook(_hook);
      _hook = nullptr;
    }
  }

  @override
  Offset toView(int window, int x, int y) {
    final view = Pointer<Void>.fromAddress(ole.viewWindow(window));
    return withMemory(sizeOf<_PointL>(), (memory) {
      final origin = memory.cast<_PointL>();
      _clientToScreen(view, origin);
      return viewPointOf(
        x: x,
        y: y,
        clientX: origin.ref.x,
        clientY: origin.ref.y,
        dpi: _dpiForWindow(view),
      );
    });
  }
}

/// Calls [ending] just before [window], one of this thread's, is destroyed, whoever destroys it.
final class WindowEnd implements Finalizable {
  WindowEnd(this.window, this.ending) {
    _hook = _setHook(
      _whCbt,
      _procedure.nativeFunction,
      nullptr,
      currentThreadId(),
    );
    if (_hook != nullptr) _unhookAtEnd.attach(this, _hook, detach: this);
  }

  final int window;
  final void Function() ending;
  _Handle _hook = nullptr;
  late final _procedure = NativeCallable<SentMessageHook>.isolateLocal(
    _heard,
    exceptionalReturn: 0,
  );

  int _heard(int code, int wParam, Pointer<Void> lParam) {
    if (code == _hcbtDestroy && wParam == window) {
      try {
        ending();
      } catch (error, stack) {
        _report(error, stack, 'while a window was destroyed');
      }
    }
    return _nextHook(nullptr, code, wParam, lParam);
  }

  void stop() {
    if (_hook == nullptr) return;
    _unhookAtEnd.detach(this);
    _unhook(_hook);
    _hook = nullptr;
    // Not under its own call.
    scheduleMicrotask(_procedure.close);
  }
}

/// Has the window [view] is in answer as Windows does by itself from now on, where it is one a stock runner made; another program's own window
/// that holds a view of Flutter is let be.
void retireRunnerOf(int view) {
  final runner = _ancestor(Pointer.fromAddress(view), _gaRoot);
  final name = comAlloc(64).cast<Uint16>();
  if (name == nullptr) return;
  final length = classNameOf(runner, name, 32);
  final stock =
      String.fromCharCodes(name.asTypedList(length)) ==
      'FLUTTER_RUNNER_WIN32_WINDOW';
  comFree(name.cast());
  if (stock) {
    _setProcedure(runner, _gwlpWndProc, _user32.lookup<Void>('DefWindowProcW'));
  }
}

/// The clipboard's own calls.
final class Win32ClipboardCalls implements WholeClipboardCalls {
  final _names = <String, int>{};

  @override
  int named(String name) => _names[name] ??= withWide(name, _registerFormat);

  @override
  int get pngFormat => named(pngFormatName);

  // Opened for this thread's window, so that the clipboard's own thread sees that the app itself is pasting and does not wait for this
  // thread to fetch what was promised (`ClipboardOwner.render`). With no such window the app's own contents are not opened here.
  @override
  bool open() {
    final window = _activeWindow();
    if (window == nullptr && _isOfApp(_clipboardOwner())) return false;
    return _openClipboard(window) != 0;
  }

  @override
  bool openAway() => _openClipboard(nullptr) != 0;

  @override
  bool get ownerAnswers {
    final owner = _clipboardOwner();
    return owner == nullptr || _isOfApp(owner) || windowAnswers(owner.address);
  }

  @override
  int get sequence => _clipboardSequence();

  static bool _isOfApp(_Handle window) =>
      window != nullptr &&
      withMemory(4, (memory) {
        _windowThread(window, memory.cast());
        return memory.cast<Uint32>().value == _thisProcess();
      });

  @override
  int get owner => _clipboardOwner().address;

  @override
  bool empty() => _emptyClipboard() != 0;

  @override
  int size(int format) {
    final block = _clipboardData(format);
    return block == nullptr ? 0 : _globalSize(block);
  }

  @override
  void close() => _closeClipboard();

  @override
  void wait() => _sleep(10);

  @override
  bool available(int format) => format != 0 && _formatAvailable(format) != 0;

  @override
  bool textNotEmpty() {
    final text = _clipboardData(cfUnicodeText);
    if (text == nullptr) return false;
    final at = _globalLock(text);
    if (at == nullptr) return false;
    try {
      return _globalSize(text) >= 2 && at.cast<Uint16>().value != 0;
    } finally {
      _globalUnlock(text);
    }
  }

  @override
  Uint8List? data(int format) => _globalBytes(_clipboardData(format));

  @override
  String narrow(Uint8List bytes) => _narrow(bytes);
}
