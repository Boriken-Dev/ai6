import 'dart:async';
import 'dart:ffi';
import 'dart:io' show File;
import 'dart:isolate';

import 'package:flutter/foundation.dart';

import '../main_view.dart';
import 'toast_state.dart';
import 'windows_notifier.dart';

// Windows' toasts through the Windows Runtime over dart:ffi, with no plug-in.
//
// The click (`ToastNotification.Activated`) comes on a thread of Windows', where no Dart of this isolate may run, and its delegate
// returns an HRESULT. So the delegate is a COM object of this file on the window's thread (a single-threaded apartment), marshalled
// once into the multithreaded apartment: the toast is given that proxy, from a helper isolate in the MTA, and whichever MTA thread
// calls it, COM delivers the call to the window's thread through its message loop, where the delegate's Dart code runs.

final _combase = DynamicLibrary.open('combase.dll');
final _ole32 = DynamicLibrary.open('ole32.dll');
final _advapi32 = DynamicLibrary.open('advapi32.dll');
final _kernel32 = DynamicLibrary.open('kernel32.dll');
final _user32 = DynamicLibrary.open('user32.dll');

typedef _P = Pointer<Void>;

final _alloc = _ole32.lookupFunction<_P Function(IntPtr), _P Function(int)>(
  'CoTaskMemAlloc',
);
final _free = _ole32.lookupFunction<Void Function(_P), void Function(_P)>(
  'CoTaskMemFree',
);
final _coInitialize = _ole32
    .lookupFunction<Int32 Function(_P, Uint32), int Function(_P, int)>(
      'CoInitializeEx',
    );
final _apartmentType = _ole32
    .lookupFunction<
      Int32 Function(Pointer<Int32>, Pointer<Int32>),
      int Function(Pointer<Int32>, Pointer<Int32>)
    >('CoGetApartmentType');
final _keepMta = _ole32
    .lookupFunction<Int32 Function(Pointer<_P>), int Function(Pointer<_P>)>(
      'CoIncrementMTAUsage',
    );
final _marshal = _ole32
    .lookupFunction<
      Int32 Function(Pointer<Uint8>, _P, Pointer<_P>),
      int Function(Pointer<Uint8>, _P, Pointer<_P>)
    >('CoMarshalInterThreadInterfaceInStream');
final _unmarshal = _ole32
    .lookupFunction<
      Int32 Function(_P, Pointer<Uint8>, Pointer<_P>),
      int Function(_P, Pointer<Uint8>, Pointer<_P>)
    >('CoGetInterfaceAndReleaseStream');
final _createString = _combase
    .lookupFunction<
      Int32 Function(Pointer<Uint16>, Uint32, Pointer<_P>),
      int Function(Pointer<Uint16>, int, Pointer<_P>)
    >('WindowsCreateString');
final _deleteString = _combase
    .lookupFunction<Int32 Function(_P), int Function(_P)>(
      'WindowsDeleteString',
    );
final _stringBuffer = _combase
    .lookupFunction<
      Pointer<Uint16> Function(_P, Pointer<Uint32>),
      Pointer<Uint16> Function(_P, Pointer<Uint32>)
    >('WindowsGetStringRawBuffer');
final _getFactory = _combase
    .lookupFunction<
      Int32 Function(_P, Pointer<Uint8>, Pointer<_P>),
      int Function(_P, Pointer<Uint8>, Pointer<_P>)
    >('RoGetActivationFactory');
final _activate = _combase
    .lookupFunction<
      Int32 Function(_P, Pointer<_P>),
      int Function(_P, Pointer<_P>)
    >('RoActivateInstance');
final _regCreateKey = _advapi32
    .lookupFunction<
      Int32 Function(
        _P,
        Pointer<Uint16>,
        Uint32,
        _P,
        Uint32,
        Uint32,
        _P,
        Pointer<_P>,
        Pointer<Uint32>,
      ),
      int Function(
        _P,
        Pointer<Uint16>,
        int,
        _P,
        int,
        int,
        _P,
        Pointer<_P>,
        Pointer<Uint32>,
      )
    >('RegCreateKeyExW');
final _regQueryValue = _advapi32
    .lookupFunction<
      Int32 Function(_P, Pointer<Uint16>, _P, _P, _P, _P),
      int Function(_P, Pointer<Uint16>, _P, _P, _P, _P)
    >('RegQueryValueExW');
final _regSetValue = _advapi32
    .lookupFunction<
      Int32 Function(_P, Pointer<Uint16>, Uint32, Uint32, _P, Uint32),
      int Function(_P, Pointer<Uint16>, int, int, _P, int)
    >('RegSetValueExW');
final _regCloseKey = _advapi32
    .lookupFunction<Int32 Function(_P), int Function(_P)>('RegCloseKey');
final _regDeleteTree = _advapi32
    .lookupFunction<
      Int32 Function(_P, Pointer<Uint16>),
      int Function(_P, Pointer<Uint16>)
    >('RegDeleteTreeW');
final _currentThread = _kernel32
    .lookupFunction<Uint32 Function(), int Function()>('GetCurrentThreadId');
final _getVariable = _kernel32
    .lookupFunction<
      Uint32 Function(Pointer<Uint16>, Pointer<Uint16>, Uint32),
      int Function(Pointer<Uint16>, Pointer<Uint16>, int)
    >('GetEnvironmentVariableW');
final _setVariable = _kernel32
    .lookupFunction<
      Int32 Function(Pointer<Uint16>, Pointer<Uint16>),
      int Function(Pointer<Uint16>, Pointer<Uint16>)
    >('SetEnvironmentVariableW');
final _currentProcessId = _kernel32
    .lookupFunction<Uint32 Function(), int Function()>('GetCurrentProcessId');
final _currentProcess = _kernel32.lookupFunction<_P Function(), _P Function()>(
  'GetCurrentProcess',
);
final _processTimes = _kernel32
    .lookupFunction<
      Int32 Function(
        _P,
        Pointer<Uint64>,
        Pointer<Uint64>,
        Pointer<Uint64>,
        Pointer<Uint64>,
      ),
      int Function(
        _P,
        Pointer<Uint64>,
        Pointer<Uint64>,
        Pointer<Uint64>,
        Pointer<Uint64>,
      )
    >('GetProcessTimes');
final _windowThread = _user32
    .lookupFunction<
      Uint32 Function(_P, Pointer<Uint32>),
      int Function(_P, Pointer<Uint32>)
    >('GetWindowThreadProcessId');
final _isIconic = _user32.lookupFunction<Int32 Function(_P), int Function(_P)>(
  'IsIconic',
);
final _showWindow = _user32
    .lookupFunction<Int32 Function(_P, Int32), int Function(_P, int)>(
      'ShowWindow',
    );
final _setForeground = _user32
    .lookupFunction<Int32 Function(_P), int Function(_P)>(
      'SetForegroundWindow',
    );

// The engine's own export that Flutter's windowing uses: the top-level window of a view. Absent in a test host or another embedder.
final _HandleOfView? _topLevelOf = () {
  try {
    return DynamicLibrary.open('flutter_windows.dll')
        .lookupFunction<_P Function(Int64, Int64), _HandleOfView>(
          'InternalFlutterWindows_WindowManager_GetTopLevelWindowHandle',
        );
  } on ArgumentError {
    return null;
  }
}();
typedef _HandleOfView = _P Function(int engine, int view);

/// `HKEY_CURRENT_USER`, sign-extended as the headers make it.
final _currentUser = Pointer<Void>.fromAddress(0x80000001 - 0x100000000);

const _sOk = 0;
const _eNoInterface = 0x80004002 - 0x100000000;
const _errorNotFound = 0x80070490 - 0x100000000;
const _coNotInitialized = 0x800401F0 - 0x100000000;
const _registryNoKey = 2;
const _aptMta = 1;
const _coinitApartmentThreaded = 2;
const _swRestore = 9;
const _regSz = 1;
const _keyQueryAndSet = 0x0003;

const _managerClass = 'Windows.UI.Notifications.ToastNotificationManager';
const _toastClass = 'Windows.UI.Notifications.ToastNotification';
const _xmlClass = 'Windows.Data.Xml.Dom.XmlDocument';
const _iidUnknown = '00000000-0000-0000-c000-000000000046';
const _iidManagerStatics = '50ac103f-d235-4598-bbef-98fe4d1a3ad4';
const _iidManagerStatics2 = '7ab93c52-0e48-4750-ba9d-1a4113981847';
const _iidHistory2 = '3bc3d253-2f31-4092-9129-8ad5abf067da';
const _iidToastFactory = '04124b20-82c6-4229-b109-fd9ed4662b53';
const _iidToast2 = '9dfb9fd1-143a-490e-90bf-b9fba7132de7';
const _iidXmlDocument = 'f7f3a506-1e87-42d6-bcfb-b8c809fa5494';
const _iidXmlDocumentIo = '6cd0e74e-ee65-4489-9ebf-ca43e87ba637';
// TypedEventHandler<ToastNotification, Object>, whose proxy and stub Windows registers.
const _iidActivated = 'ab54de2d-97d9-5528-b6ad-105afe156530';

/// The process's environment variable that names the click delegate and its proxy, for the isolate after a hot restart.
///
/// It holds addresses of this process, and a process this one starts inherits it: so it begins with this process's id and creation
/// time (ids are used again), and a value that names another process is not read.
const toastHandlerVariable = 'CANEY_TOAST_HANDLER';

/// This process, as [toastHandlerVariable] names it: its id and its creation time, in hexadecimal.
String processStamp() => _using((arena) {
  final times = arena.zeroed<Uint64>(32);
  final got = _processTimes(
    _currentProcess(),
    times,
    times + 1,
    times + 2,
    times + 3,
  );
  final created = got == 0 ? 0 : times.value;
  return '${_currentProcessId().toRadixString(16)} ${created.toRadixString(16)}';
});

/// The delegate and its proxy that [value] of [toastHandlerVariable] names, when it names this process ([stamp]); null otherwise.
({int delegate, int proxy})? readHandlerVariable(String? value, String stamp) {
  final parts = value?.split(' ');
  if (parts == null || parts.length != 4) return null;
  if ('${parts[0]} ${parts[1]}' != stamp) return null;
  final delegate = int.tryParse(parts[2], radix: 16);
  final proxy = int.tryParse(parts[3], radix: 16);
  if (delegate == null || delegate == 0 || proxy == null) return null;
  return (delegate: delegate, proxy: proxy);
}

/// The key Windows knows an application id by, under `HKEY_CURRENT_USER`.
String appIdKey(String appId) => r'Software\Classes\AppUserModelId\' + appId;

/// Windows' own record of an application id that has shown a toast, with the person's choice for it.
String appIdSettingsKey(String appId) =>
    r'Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\' +
    appId;

Pointer<Uint8> _zeroed(int bytes) {
  final memory = _alloc(bytes).cast<Uint8>();
  if (memory == nullptr) throw StateError('Out of memory.');
  memory.asTypedList(bytes).fillRange(0, bytes, 0);
  return memory;
}

/// Memory of this file's calls, freed together.
final class _Arena {
  final _held = <_P>[];
  final _strings = <_P>[];
  final _objects = <_P>[];

  Pointer<T> zeroed<T extends NativeType>(int bytes) {
    final memory = _zeroed(bytes);
    _held.add(memory.cast());
    return memory.cast();
  }

  Pointer<Uint16> wide(String text) {
    final memory = zeroed<Uint16>((text.length + 1) * 2);
    memory.asTypedList(text.length).setAll(0, text.codeUnits);
    return memory;
  }

  Pointer<Uint8> guid(String text) {
    final hex = text.replaceAll('-', '');
    final bytes = ByteData(16)
      ..setUint32(0, int.parse(hex.substring(0, 8), radix: 16), Endian.little)
      ..setUint16(4, int.parse(hex.substring(8, 12), radix: 16), Endian.little)
      ..setUint16(
        6,
        int.parse(hex.substring(12, 16), radix: 16),
        Endian.little,
      );
    for (var at = 0; at < 8; at++) {
      bytes.setUint8(
        8 + at,
        int.parse(hex.substring(16 + 2 * at, 18 + 2 * at), radix: 16),
      );
    }
    final memory = zeroed<Uint8>(16);
    memory.asTypedList(16).setAll(0, bytes.buffer.asUint8List());
    return memory;
  }

  _P string(String text) {
    final out = zeroed<_P>(8);
    _check(_createString(wide(text), text.length, out), 'WindowsCreateString');
    _strings.add(out.value);
    return out.value;
  }

  /// [object], released with the arena.
  _P own(_P object) {
    _objects.add(object);
    return object;
  }

  void free() {
    for (final object in _objects.reversed) {
      _release(object);
    }
    for (final string in _strings) {
      _deleteString(string);
    }
    for (final memory in _held) {
      _free(memory);
    }
  }
}

T _using<T>(T Function(_Arena arena) use) {
  final arena = _Arena();
  try {
    return use(arena);
  } finally {
    arena.free();
  }
}

void _check(int result, String call) {
  if (result < 0) throw ToastFailure(call, result);
}

_P _slot(_P object, int slot) =>
    object.cast<Pointer<Pointer<Void>>>().value[slot];

int _release(_P object) => _slot(object, 2)
    .cast<NativeFunction<Uint32 Function(_P)>>()
    .asFunction<int Function(_P)>()(object);

int _call1(_P object, int slot, _P a) => _slot(object, slot)
    .cast<NativeFunction<Int32 Function(_P, _P)>>()
    .asFunction<int Function(_P, _P)>()(object, a);

int _call2(_P object, int slot, _P a, _P b) => _slot(object, slot)
    .cast<NativeFunction<Int32 Function(_P, _P, _P)>>()
    .asFunction<int Function(_P, _P, _P)>()(object, a, b);

int _call3(_P object, int slot, _P a, _P b, _P c) => _slot(object, slot)
    .cast<NativeFunction<Int32 Function(_P, _P, _P, _P)>>()
    .asFunction<int Function(_P, _P, _P, _P)>()(object, a, b, c);

_P _query(_Arena arena, _P object, String iid) {
  final out = arena.zeroed<_P>(8);
  final query = _slot(object, 0)
      .cast<NativeFunction<Int32 Function(_P, Pointer<Uint8>, Pointer<_P>)>>()
      .asFunction<int Function(_P, Pointer<Uint8>, Pointer<_P>)>();
  _check(query(object, arena.guid(iid), out), 'QueryInterface');
  return arena.own(out.value);
}

/// A method that answers an object: owned by [arena].
_P _get(_Arena arena, _P object, int slot, String call, [_P? argument]) {
  final out = arena.zeroed<_P>(8);
  _check(
    argument == null
        ? _call1(object, slot, out.cast())
        : _call2(object, slot, argument, out.cast()),
    call,
  );
  return arena.own(out.value);
}

_P _factory(_Arena arena, String className, String iid) {
  final out = arena.zeroed<_P>(8);
  _check(
    _getFactory(arena.string(className), arena.guid(iid), out),
    'RoGetActivationFactory',
  );
  return arena.own(out.value);
}

String _dartString(_P string) {
  if (string == nullptr) return '';
  final length = _zeroed(4).cast<Uint32>();
  try {
    final units = _stringBuffer(string, length);
    return String.fromCharCodes(units.asTypedList(length.value));
  } finally {
    _free(length.cast());
  }
}

_P _history(_Arena arena) => _get(
  arena,
  _query(
    arena,
    _factory(arena, _managerClass, _iidManagerStatics),
    _iidManagerStatics2,
  ),
  6,
  'get_History',
);

/// What a helper isolate's show gives back: the toast and the token of its click, or the call that failed.
typedef _Shown = ({int toast, int identity, int token, String? call, int code});

// Runs in a helper isolate, in the MTA: the toast is made, given the delegate's proxy and shown there.
_Shown _showInMta(
  String appId,
  String tag,
  String group,
  String xml,
  int proxy,
) => _using((arena) {
  final type = arena.zeroed<Int32>(4);
  final qualifier = arena.zeroed<Int32>(4);
  final apartment = _apartmentType(type, qualifier);
  if (apartment < 0 || type.value != _aptMta) {
    return (
      toast: 0,
      identity: 0,
      token: 0,
      call: 'CoGetApartmentType (the helper is not in the MTA)',
      code: apartment,
    );
  }
  _P toast = nullptr;
  try {
    final document = arena.own(_activateXml(arena));
    _check(
      _call1(_query(arena, document, _iidXmlDocumentIo), 6, arena.string(xml)),
      'LoadXml',
    );
    final out = arena.zeroed<_P>(8);
    _check(
      _call2(
        _factory(arena, _toastClass, _iidToastFactory),
        6,
        _query(arena, document, _iidXmlDocument),
        out.cast(),
      ),
      'CreateToastNotification',
    );
    toast = out.value;
    final toast2 = _query(arena, toast, _iidToast2);
    _check(_call1(toast2, 6, arena.string(tag)), 'put_Tag');
    _check(_call1(toast2, 8, arena.string(group)), 'put_Group');
    final token = arena.zeroed<Int64>(8);
    _check(
      _call2(toast, 11, Pointer.fromAddress(proxy), token.cast()),
      'add_Activated',
    );
    final notifier = _get(
      arena,
      _factory(arena, _managerClass, _iidManagerStatics),
      7,
      'CreateToastNotifierWithId',
      arena.string(appId),
    );
    final shown = _call1(notifier, 6, toast);
    if (shown < 0) {
      _removeActivated(toast, token.value);
      throw ToastFailure('Show', shown);
    }
    final identity = _query(arena, toast, _iidUnknown).address;
    return (
      toast: toast.address,
      identity: identity,
      token: token.value,
      call: null,
      code: 0,
    );
  } on ToastFailure catch (failure) {
    if (toast != nullptr) _release(toast);
    return (
      toast: 0,
      identity: 0,
      token: 0,
      call: failure.call,
      code: failure.code,
    );
  }
});

_P _activateXml(_Arena arena) {
  final out = arena.zeroed<_P>(8);
  _check(_activate(arena.string(_xmlClass), out), 'RoActivateInstance');
  return out.value;
}

void _removeActivated(_P toast, int token) => _slot(toast, 12)
    .cast<NativeFunction<Int32 Function(_P, Int64)>>()
    .asFunction<int Function(_P, int)>()(toast, token);

// Runs in a helper isolate, in the MTA, where the toast was given the proxy: its click is let go, then the toast.
void _releaseInMta(int toast, int token) {
  final object = Pointer<Void>.fromAddress(toast);
  _removeActivated(object, token);
  _release(object);
}

// Runs in a helper isolate, in the MTA: the delegate's proxy there.
({int proxy, int code}) _unmarshalInMta(int stream) => _using((arena) {
  final out = arena.zeroed<_P>(8);
  final result = _unmarshal(
    Pointer.fromAddress(stream),
    arena.guid(_iidActivated),
    out,
  );
  return (proxy: result < 0 ? 0 : out.value.address, code: result);
});

String? _variable(String name) => _using((arena) {
  final buffer = arena.zeroed<Uint16>(128 * 2);
  final length = _getVariable(arena.wide(name), buffer, 128);
  if (length == 0 || length >= 128) return null;
  return String.fromCharCodes(buffer.asTypedList(length));
});

void _setVariableTo(String name, String value) =>
    _using((arena) => _setVariable(arena.wide(name), arena.wide(value)));

// The top-level window of the main view: the one the app made in Dart, else, of the views with a window, the one with the lowest id
// (the runner's own, view 0, where it made one; with none the engine still names a view 0 to Dart, with no window behind it).
int _mainWindow() {
  final topLevelOf = _topLevelOf;
  if (topLevelOf == null) return 0;
  return mainViewWindow((engine, view) {
        final window = topLevelOf(engine, view).address;
        return window == 0 ? null : window;
      }) ??
      0;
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

/// [ToastSystem] over the Windows Runtime.
///
/// The click delegate lives as long as the process, and its address and its proxy's are kept in [toastHandlerVariable]: after a
/// hot restart the next isolate points the delegate at its own code when it makes its notifier, so a toast of the earlier isolate
/// that is clicked meets live code, which does nothing with it.
final class Win32Toasts implements ToastSystem {
  Win32Toasts._() {
    final kept = readHandlerVariable(_variable(toastHandlerVariable), _stamp);
    if (kept != null) {
      Pointer<_P>.fromAddress(kept.delegate).value = _vtable.cast();
      if (kept.proxy != 0) {
        _delegate = kept.delegate;
        _proxy = kept.proxy;
      }
    }
  }

  final _stamp = processStamp();

  /// This isolate's.
  static final instance = Win32Toasts._();

  int _proxy = 0;
  late final _readiness = ToastReadiness(_mainWindow, _prepare);
  final _notifiers = <String, int>{};
  final _clicks = ToastClicks();
  // The toasts shown, by the same address: the objects.
  final _toasts = <int, int>{};

  late final Pointer<_P> _vtable = () {
    final callables = <NativeCallable<Function>>[
      NativeCallable<
        Int32 Function(_P, Pointer<Uint8>, Pointer<_P>)
      >.isolateLocal(_queryDelegate, exceptionalReturn: _eNoInterface),
      NativeCallable<Uint32 Function(_P)>.isolateLocal(
        _addRefDelegate,
        exceptionalReturn: 1,
      ),
      NativeCallable<Uint32 Function(_P)>.isolateLocal(
        _releaseDelegate,
        exceptionalReturn: 1,
      ),
      NativeCallable<Int32 Function(_P, _P, _P)>.isolateLocal(
        _invoke,
        exceptionalReturn: _sOk,
      ),
    ];
    final vtable = _zeroed(callables.length * 8).cast<_P>();
    for (var at = 0; at < callables.length; at++) {
      vtable[at] = callables[at].nativeFunction.cast();
    }
    return vtable;
  }();

  // The delegate's identity: IUnknown and the handler's own interface. It lives as long as the process, so it counts nothing.
  static int _queryDelegate(_P self, Pointer<Uint8> iid, Pointer<_P> out) {
    final asked = _guidText(iid);
    if (asked == _iidUnknown || asked == _iidActivated) {
      out.value = self;
      return _sOk;
    }
    out.value = nullptr;
    return _eNoInterface;
  }

  static int _addRefDelegate(_P self) => 2;
  static int _releaseDelegate(_P self) => 1;

  static int _invoke(_P self, _P sender, _P arguments) {
    try {
      if (sender == nullptr) return _sOk;
      final identity = _using((arena) => _query(arena, sender, _iidUnknown))
          .address;
      instance._clicks.clicked(identity);
    } catch (error, stack) {
      _report(error, stack, 'while a notice was clicked');
    }
    return _sOk;
  }

  static String _guidText(Pointer<Uint8> iid) {
    final b = iid.asTypedList(16);
    String h(int at) => b[at].toRadixString(16).padLeft(2, '0');
    return '${h(3)}${h(2)}${h(1)}${h(0)}-${h(5)}${h(4)}-${h(7)}${h(6)}-'
        '${h(8)}${h(9)}-${[for (var at = 10; at < 16; at++) h(at)].join()}';
  }

  ({String? reason, bool lasts}) _prepare(int window) {
    final reason = _prepareWith(window);
    return (reason: reason, lasts: !_mayPass);
  }

  // Whether the last reason of [_prepareWith] may pass: COM's calls that make the click's proxy.
  bool _mayPass = false;

  String? _prepareWith(int window) {
    _mayPass = false;
    if (_windowThread(Pointer.fromAddress(window), nullptr) !=
        _currentThread()) {
      return 'Flutter runs Dart on another thread than the window\'s, where a click on a notice could not reach it.';
    }
    final apartment = _using((arena) {
      final type = arena.zeroed<Int32>(4);
      final qualifier = arena.zeroed<Int32>(4);
      var result = _apartmentType(type, qualifier);
      if (result == _coNotInitialized) {
        // Kept for the process: the window's thread stays in its apartment until it ends.
        result = _coInitialize(nullptr, _coinitApartmentThreaded);
        if (result >= 0) result = _apartmentType(type, qualifier);
      }
      return result < 0 ? result : (type.value == _aptMta ? -1 : 0);
    });
    if (apartment == -1) {
      return 'The window\'s thread is in COM\'s multithreaded apartment, where a click on a notice would not be delivered to it.';
    }
    if (apartment < 0) {
      return 'COM could not be started on the window\'s thread (0x${(apartment & 0xFFFFFFFF).toRadixString(16)}).';
    }
    try {
      _using((arena) => _factory(arena, _managerClass, _iidManagerStatics));
    } on ToastFailure catch (failure) {
      return 'This Windows has no toast notifications ($failure).';
    }
    if (_proxy != 0) return null;
    return _using((arena) {
      // The MTA is kept for the process, so the proxy made in it stays valid while no thread of the app is in it.
      final cookie = arena.zeroed<_P>(8);
      final kept = _keepMta(cookie);
      if (kept < 0) {
        _mayPass = true;
        return 'COM\'s multithreaded apartment could not be kept (0x${(kept & 0xFFFFFFFF).toRadixString(16)}).';
      }
      final delegate = _zeroed(8).cast<_P>();
      delegate.value = _vtable.cast();
      final stream = arena.zeroed<_P>(8);
      final marshalled = _marshal(
        arena.guid(_iidActivated),
        delegate.cast(),
        stream,
      );
      if (marshalled < 0) {
        _free(delegate.cast());
        _mayPass = true;
        return 'The click of a notice could not be marshalled (0x${(marshalled & 0xFFFFFFFF).toRadixString(16)}).';
      }
      _pendingStream = stream.value.address;
      _setVariableTo(
        toastHandlerVariable,
        '$_stamp ${delegate.address.toRadixString(16)} 0',
      );
      _delegate = delegate.address;
      return null;
    });
  }

  int _pendingStream = 0;
  int _delegate = 0;

  Future<int>? _proxyMade;

  // Made once, for every notifier of the isolate.
  Future<int> _proxyInMta() =>
      _proxy != 0 ? Future.value(_proxy) : _proxyMade ??= _unmarshalProxy();

  Future<int> _unmarshalProxy() async {
    final stream = _pendingStream;
    _pendingStream = 0;
    final made = await _inMta(stream, _unmarshalInMta);
    if (made.code < 0) {
      throw ToastFailure('CoGetInterfaceAndReleaseStream', made.code);
    }
    _proxy = made.proxy;
    _setVariableTo(
      toastHandlerVariable,
      '$_stamp ${_delegate.toRadixString(16)} ${_proxy.toRadixString(16)}',
    );
    return _proxy;
  }

  @override
  String? get unavailable => _readiness.reason;

  @override
  int setting(String appId) => _using((arena) {
    // Kept for the isolate: one notifier object for each id.
    final notifier = _notifiers[appId] ??= () {
      final out = arena.zeroed<_P>(8);
      _check(
        _call2(
          _factory(arena, _managerClass, _iidManagerStatics),
          7,
          arena.string(appId),
          out.cast(),
        ),
        'CreateToastNotifierWithId',
      );
      return out.value.address;
    }();
    final value = arena.zeroed<Int32>(4);
    final result = _call1(Pointer.fromAddress(notifier), 8, value.cast());
    if (result == _errorNotFound) return toastSettingUnknown;
    _check(result, 'get_Setting');
    return value.value;
  });

  @override
  void register(String appId, {required String displayName, String? iconUri}) =>
      _using((arena) {
        final key = arena.zeroed<_P>(8);
        final created = _regCreateKey(
          _currentUser,
          arena.wide(appIdKey(appId)),
          0,
          nullptr,
          0,
          _keyQueryAndSet,
          nullptr,
          key,
          nullptr,
        );
        if (created != 0) throw ToastFailure('RegCreateKeyExW', created);
        try {
          // What the app's installer gave stays.
          String? there(String valueName) {
            final name = arena.wide(valueName);
            final size = arena.zeroed<Uint32>(4);
            final asked = _regQueryValue(
              key.value,
              name,
              nullptr,
              nullptr,
              nullptr,
              size.cast(),
            );
            if (asked == _registryNoKey) return null;
            if (asked != 0) throw ToastFailure('RegQueryValueExW', asked);
            final units = size.value ~/ 2;
            if (units == 0) return '';
            final text = arena.zeroed<Uint16>(size.value + 2);
            final read = _regQueryValue(
              key.value,
              name,
              nullptr,
              nullptr,
              text.cast(),
              size.cast(),
            );
            if (read != 0) throw ToastFailure('RegQueryValueExW', read);
            final ended = text
                .asTypedList(units)
                .takeWhile((unit) => unit != 0);
            return String.fromCharCodes(ended);
          }

          void set(String valueName, String text) {
            final result = _regSetValue(
              key.value,
              arena.wide(valueName),
              0,
              _regSz,
              arena.wide(text).cast(),
              (text.length + 1) * 2,
            );
            if (result != 0) throw ToastFailure('RegSetValueExW', result);
          }

          if (there('DisplayName') == null) set('DisplayName', displayName);
          if (iconUri != null) {
            final icon = there('IconUri');
            if (icon == null ||
                !keepsIcon(icon, exists: (path) => File(path).existsSync())) {
              set('IconUri', iconUri);
            }
          }
        } finally {
          _regCloseKey(key.value);
        }
      });

  @override
  void unregister(String appId) {
    _using((arena) {
      try {
        _call1(_history(arena), 12, arena.string(appId));
      } on ToastFailure {
        // No toasts to take away where Windows has none.
      }
      for (final key in [appIdKey(appId), appIdSettingsKey(appId)]) {
        final result = _regDeleteTree(_currentUser, arena.wide(key));
        if (result != 0 && result != _registryNoKey) {
          throw ToastFailure('RegDeleteTreeW', result);
        }
      }
    });
    final notifier = _notifiers.remove(appId);
    if (notifier != null) _release(Pointer.fromAddress(notifier));
  }

  @override
  Future<ShownToast> show(
    String appId, {
    required String tag,
    required String group,
    required String xml,
    required VoidCallback onActivated,
  }) async {
    _clicks.begin();
    try {
      final proxy = await _proxyInMta();
      final shown = await _showFromMta(appId, tag, group, xml, proxy);
      if (shown.call case final call?) throw ToastFailure(call, shown.code);
      final toast = _Win32Toast(this, shown.toast, shown.identity, shown.token);
      _toasts[shown.identity] = shown.toast;
      _clicks.shown(shown.identity, onActivated);
      return toast;
    } finally {
      _clicks.end();
    }
  }

  @override
  void remove(String appId, {required String tag, required String group}) {
    try {
      _using(
        (arena) => _call3(
          _history(arena),
          8,
          arena.string(tag),
          arena.string(group),
          arena.string(appId),
        ),
      );
    } on ToastFailure {
      // Windows took it away already, or never showed it.
    }
  }

  /// The tags and groups Windows holds for [appId] in its notification centre, read back from its history.
  List<({String tag, String group})> history(String appId) => _using((arena) {
    final view = _get(
      arena,
      _query(arena, _history(arena), _iidHistory2),
      7,
      'GetHistoryWithId',
      arena.string(appId),
    );
    final size = arena.zeroed<Uint32>(4);
    _check(_call1(view, 7, size.cast()), 'get_Size');
    final at = _slot(view, 6)
        .cast<NativeFunction<Int32 Function(_P, Uint32, Pointer<_P>)>>()
        .asFunction<int Function(_P, int, Pointer<_P>)>();
    return [
      for (var index = 0; index < size.value; index++)
        () {
          final out = arena.zeroed<_P>(8);
          _check(at(view, index, out), 'GetAt');
          final toast2 = _query(arena, arena.own(out.value), _iidToast2);
          String text(int slot, String call) {
            final string = arena.zeroed<_P>(8);
            _check(_call1(toast2, slot, string.cast()), call);
            try {
              return _dartString(string.value);
            } finally {
              _deleteString(string.value);
            }
          }

          return (tag: text(7, 'get_Tag'), group: text(9, 'get_Group'));
        }(),
    ];
  });

  /// Calls the click of every toast shown as Windows does: through the delegate's proxy, from a thread of the MTA, with the toast as
  /// its sender, or of [toasts]. The number of calls that answered `S_OK`.
  @visibleForTesting
  Future<int> activateFromMta([List<int>? toasts]) async {
    final proxy = await _proxyInMta();
    var answered = 0;
    for (final toast in toasts ?? _toasts.values.toList()) {
      if (await _activateFromMta(proxy, toast) == _sOk) answered++;
    }
    return answered;
  }

  /// The addresses of the toasts shown, for [activateFromMta] in the isolate after a hot restart.
  @visibleForTesting
  List<int> get shownToasts => _toasts.values.toList();

  /// The `ToastNotifier` kept for [appId], or 0.
  @visibleForTesting
  int notifierObject(String appId) => _notifiers[appId] ?? 0;

  @override
  void bringToFront() {
    final window = Pointer<Void>.fromAddress(_mainWindow());
    if (window == nullptr) return;
    if (_isIconic(window) != 0) _showWindow(window, _swRestore);
    _setForeground(window);
  }
}

final class _Win32Toast implements ShownToast {
  _Win32Toast(this._system, this._toast, this._identity, this._token);

  final Win32Toasts _system;
  final int _toast;
  final int _identity;
  final int _token;
  bool _released = false;

  @override
  void release() {
    if (_released) return;
    _released = true;
    _system._clicks.forget(_identity);
    _system._toasts.remove(_identity);
    unawaited(_releaseFromMta(_toast, _token));
  }
}

// Top-level, so that what each closure sent to the helper isolate holds is its arguments alone.
Future<T> _inMta<T>(int argument, T Function(int argument) run) =>
    Isolate.run(() => run(argument));

Future<_Shown> _showFromMta(
  String appId,
  String tag,
  String group,
  String xml,
  int proxy,
) => Isolate.run(() => _showInMta(appId, tag, group, xml, proxy));

Future<void> _releaseFromMta(int toast, int token) =>
    Isolate.run(() => _releaseInMta(toast, token));

Future<int> _activateFromMta(int proxy, int toast) => Isolate.run(() {
  final delegate = Pointer<Void>.fromAddress(proxy);
  return _slot(delegate, 3)
      .cast<NativeFunction<Int32 Function(_P, _P, _P)>>()
      .asFunction<int Function(_P, _P, _P)>()(
    delegate,
    Pointer.fromAddress(toast),
    nullptr,
  );
});
