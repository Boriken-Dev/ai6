import 'dart:ffi';

import 'package:flutter/foundation.dart';

import 'keep_awake_system.dart';

/// The calls of a power request, which belongs to the process and not to a thread.
abstract interface class PowerCalls {
  /// `PowerCreateRequest` with [why] as its reason; 0 when refused.
  int create(String why);

  /// `PowerSetRequest` of the `POWER_REQUEST_TYPE` [type].
  bool set(int request, int type);

  /// `PowerClearRequest`.
  void clear(int request, int type);

  /// `CloseHandle`.
  void close(int request);
}

// PowerRequestDisplayRequired, PowerRequestSystemRequired.
const _types = [0, 1];

// `PowerCreateRequest` refuses a longer reason.
const _longestReason = 32766;

/// One power request for each hold, so that `powercfg /requests` shows each reason; Windows counts them.
final class Win32Awake implements AwakeSystem {
  Win32Awake([PowerCalls? calls]) : _calls = calls ?? Win32PowerCalls();

  final PowerCalls _calls;

  @override
  bool get available => true;

  @override
  AwakeGrip grip(String why, ValueChanged<bool> tell) {
    final request = _calls.create(cutTo(why, _longestReason));
    if (request == 0) return const NoAwake();
    final held = _Request(_calls, request);
    for (final type in _types) {
      if (!_calls.set(request, type)) {
        held.release();
        return const NoAwake();
      }
      held.set.add(type);
    }
    tell(true);
    return held;
  }
}

final class _Request implements AwakeGrip {
  _Request(this._calls, this._request);

  final PowerCalls _calls;
  final int _request;
  final set = <int>[];

  @override
  void release() {
    for (final type in set) {
      _calls.clear(_request, type);
    }
    _calls.close(_request);
  }
}

// REASON_CONTEXT with a simple string; the rest of its union is the longer form's.
final class _Reason extends Struct {
  @Uint32()
  external int version;
  @Uint32()
  external int flags;
  external Pointer<Uint16> text;
  @Uint64()
  external int unused1;
  @Uint64()
  external int unused2;
}

final _kernel32 = DynamicLibrary.open('kernel32.dll');
final _allocate = _kernel32
    .lookupFunction<
      Pointer<Void> Function(Uint32, UintPtr),
      Pointer<Void> Function(int, int)
    >('GlobalAlloc');
final _free = _kernel32
    .lookupFunction<
      Pointer<Void> Function(Pointer<Void>),
      Pointer<Void> Function(Pointer<Void>)
    >('GlobalFree');
final _createRequest = _kernel32
    .lookupFunction<
      IntPtr Function(Pointer<_Reason>),
      int Function(Pointer<_Reason>)
    >('PowerCreateRequest');
final _setRequest = _kernel32
    .lookupFunction<Int32 Function(IntPtr, Int32), int Function(int, int)>(
      'PowerSetRequest',
    );
final _clearRequest = _kernel32
    .lookupFunction<Int32 Function(IntPtr, Int32), int Function(int, int)>(
      'PowerClearRequest',
    );
final _closeHandle = _kernel32
    .lookupFunction<Int32 Function(IntPtr), int Function(int)>('CloseHandle');

/// The calls of `kernel32.dll`.
final class Win32PowerCalls implements PowerCalls {
  @override
  int create(String why) {
    // GPTR: fixed and zeroed, so the text ends in a zero and the version is POWER_REQUEST_CONTEXT_VERSION.
    final text = _allocate(0x40, (why.length + 1) * 2).cast<Uint16>();
    final reason = _allocate(0x40, sizeOf<_Reason>()).cast<_Reason>();
    try {
      if (text == nullptr || reason == nullptr) return 0;
      for (var i = 0; i < why.length; i++) {
        text[i] = why.codeUnitAt(i);
      }
      // POWER_REQUEST_CONTEXT_SIMPLE_STRING.
      reason.ref
        ..flags = 1
        ..text = text;
      final request = _createRequest(reason);
      // INVALID_HANDLE_VALUE.
      return request == -1 ? 0 : request;
    } finally {
      // Windows keeps a copy of the reason.
      _free(reason.cast());
      _free(text.cast());
    }
  }

  @override
  bool set(int request, int type) => _setRequest(request, type) != 0;

  @override
  void clear(int request, int type) => _clearRequest(request, type);

  @override
  void close(int request) => _closeHandle(request);
}
