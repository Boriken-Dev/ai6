import 'dart:ffi';
import 'dart:io' show Platform;

/// Whether the person's session is locked: the lock screen is up and nobody looks at any window.
abstract interface class SessionLock {
  bool get locked;
}

/// The session lock of this platform; null where none is asked (only Windows has one).
SessionLock? platformSessionLock() =>
    Platform.isWindows ? WindowsSessionLock() : null;

/// `WTSINFOEXW`'s `Level` and `SessionFlags` of `WTS_SESSION_INFO_1`: whether they say locked. `SessionFlags` is
/// `WTS_SESSIONSTATE_LOCK` (0) or `WTS_SESSIONSTATE_UNLOCK` (1); anything else, and another level, is not a lock.
bool sessionFlagsSayLocked(int level, int flags) => level == 1 && flags == 0;

/// Asks Windows, on each read, through `WTSQuerySessionInformationW(WTSSessionInfoEx)` for this process's session; no window or
/// hook is needed, and a call that fails says unlocked.
final class WindowsSessionLock implements SessionLock {
  static const _wtsCurrentSession = 0xFFFFFFFF;
  static const _wtsSessionInfoEx = 25;
  // `WTSINFOEXW`: `Level` (4 bytes), then the level's union on an 8 byte boundary: `SessionId`, `SessionState`, `SessionFlags`.
  static const _flagsAt = 16;
  static const _size = _flagsAt + 4;

  static final _query = DynamicLibrary.open('wtsapi32.dll')
      .lookupFunction<
        Int32 Function(
          Pointer<Void>,
          Uint32,
          Int32,
          Pointer<Pointer<Uint8>>,
          Pointer<Uint32>,
        ),
        int Function(
          Pointer<Void>,
          int,
          int,
          Pointer<Pointer<Uint8>>,
          Pointer<Uint32>,
        )
      >('WTSQuerySessionInformationW');
  static final _release = DynamicLibrary.open('wtsapi32.dll')
      .lookupFunction<
        Void Function(Pointer<Uint8>),
        void Function(Pointer<Uint8>)
      >('WTSFreeMemory');
  static final _alloc = DynamicLibrary.open('ole32.dll')
      .lookupFunction<
        Pointer<Uint8> Function(IntPtr),
        Pointer<Uint8> Function(int)
      >('CoTaskMemAlloc');
  static final _free = DynamicLibrary.open('ole32.dll')
      .lookupFunction<
        Void Function(Pointer<Uint8>),
        void Function(Pointer<Uint8>)
      >('CoTaskMemFree');

  @override
  bool get locked {
    // One block holds the answer's pointer and its length.
    final out = _alloc(16);
    if (out == nullptr) return false;
    try {
      final buffer = out.cast<Pointer<Uint8>>();
      final length = (out + sizeOf<IntPtr>()).cast<Uint32>();
      if (_query(
            nullptr,
            _wtsCurrentSession,
            _wtsSessionInfoEx,
            buffer,
            length,
          ) ==
          0) {
        return false;
      }
      final info = buffer.value;
      try {
        if (info == nullptr || length.value < _size) return false;
        return sessionFlagsSayLocked(
          info.cast<Uint32>().value,
          (info + _flagsAt).cast<Int32>().value,
        );
      } finally {
        _release(info);
      }
    } finally {
      _free(out);
    }
  }
}
