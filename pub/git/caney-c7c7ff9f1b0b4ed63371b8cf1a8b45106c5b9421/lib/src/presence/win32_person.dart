import 'dart:async';
import 'dart:ffi';

import 'package:flutter/foundation.dart';

import 'person_here.dart';
import 'system_person.dart';
import 'win32_session_thread.dart';

/// The time between two values of Windows' 32-bit count of milliseconds, which starts again every 49.7 days: a longer one looks shorter.
/// An input that came after [now] was read is no time ago.
Duration ticksSince(int last, int now) {
  final gap = (now - last) & 0xFFFFFFFF;
  return Duration(milliseconds: gap > 0xFFFFFFFF - 60000 ? 0 : gap);
}

/// What a session's messages come to. A remote session that was left cannot be seen, whether Windows locked it or not.
final class SessionChanges {
  bool locked = false;
  bool _left = false;

  /// `WM_WTSSESSION_CHANGE`'s wParam; null for one that says nothing here.
  PersonEvent? session(int reason) {
    switch (reason) {
      // WTS_CONSOLE_CONNECT, WTS_REMOTE_CONNECT.
      case 1 || 3:
        _left = false;
      // WTS_CONSOLE_DISCONNECT, WTS_REMOTE_DISCONNECT.
      case 2 || 4:
        _left = true;
      // WTS_SESSION_LOCK, WTS_SESSION_UNLOCK.
      case 7:
        locked = true;
      case 8:
        locked = _left = false;
      default:
        return null;
    }
    return locked || _left ? PersonEvent.locked : PersonEvent.unlocked;
  }

  /// `WM_POWERBROADCAST`'s wParam.
  static PersonEvent? power(int change) => switch (change) {
    // PBT_APMSUSPEND.
    4 => PersonEvent.sleeping,
    // PBT_APMRESUMECRITICAL, PBT_APMRESUMESUSPEND, PBT_APMRESUMEAUTOMATIC.
    6 || 7 || 0x12 => PersonEvent.woke,
    _ => null,
  };
}

// LASTINPUTINFO.
final class _LastInput extends Struct {
  @Uint32()
  external int size;
  @Uint32()
  external int time;
}

final _user32 = DynamicLibrary.open('user32.dll');
final _kernel32 = DynamicLibrary.open('kernel32.dll');
final _lastInputInfo = _user32
    .lookupFunction<
      Int32 Function(Pointer<_LastInput>),
      int Function(Pointer<_LastInput>)
    >('GetLastInputInfo');
final _tickCount = _kernel32.lookupFunction<Uint32 Function(), int Function()>(
  'GetTickCount',
);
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

/// Since the last input of this process's session, a remote one's its own.
Duration? _sinceLastInput() {
  final info = _allocate(0x40, sizeOf<_LastInput>()).cast<_LastInput>();
  if (info == nullptr) return null;
  try {
    info.ref.size = sizeOf<_LastInput>();
    if (_lastInputInfo(info) == 0) return null;
    return ticksSince(info.ref.time, _tickCount());
  } finally {
    _free(info.cast());
  }
}

/// Windows: `GetLastInputInfo`, and the session's and the power's messages to a hidden window.
/// Early at the sign-in Windows may refuse them: what failed is tried again while somebody listens, after longer and longer.
final class Win32Person implements PersonSystem {
  Win32Person({this.start = startSessionThread, this.pause = pauseAfter});

  final Future<SessionThread?> Function(void Function(PersonEvent event) tell)
  start;
  final Duration Function(int failures) pause;

  bool _listening = false;
  int _failures = 0;
  Future<void> _starting = Future.value();
  Timer? _again;
  SessionThread? _thread;

  /// The hidden window while it hears.
  @visibleForTesting
  int? get window => _thread?.window;

  @override
  Future<PersonHereReach> reach() async {
    await _starting;
    return PersonHereReach(
      idle: IdleReach.computer,
      // Known once somebody listens.
      lock: !_listening || (_thread?.lock ?? false),
      sleep: !_listening || (_thread?.sleep ?? false),
    );
  }

  @override
  Future<Duration?> untouchedFor() async => _sinceLastInput();

  @override
  Future<void> listen(void Function(PersonEvent event) tell) {
    _listening = true;
    _failures = 0;
    return _starting = _start(tell);
  }

  Future<void> _start(void Function(PersonEvent event) tell) async {
    _thread = await start(tell);
    if (_thread != null || !_listening) return;
    _again = Timer(pause(++_failures), () => _starting = _start(tell));
  }

  @override
  Future<void> stop() async {
    _listening = false;
    _again?.cancel();
    await _starting;
    final thread = _thread;
    _thread = null;
    await thread?.end();
  }
}
