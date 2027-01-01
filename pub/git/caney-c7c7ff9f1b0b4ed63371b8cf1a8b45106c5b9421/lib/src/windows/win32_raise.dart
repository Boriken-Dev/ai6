import 'dart:ffi';

import 'package:flutter/foundation.dart';

typedef _Handle = Pointer<Void>;

final _user32 = DynamicLibrary.open('user32.dll');
final _place = _user32
    .lookupFunction<
      Int32 Function(_Handle, IntPtr, Int32, Int32, Int32, Int32, Uint32),
      int Function(_Handle, int, int, int, int, int, int)
    >('SetWindowPos');
final _long = _user32
    .lookupFunction<
      IntPtr Function(_Handle, Int32),
      int Function(_Handle, int)
    >('GetWindowLongPtrW');
final _related = _user32
    .lookupFunction<
      _Handle Function(_Handle, Uint32),
      _Handle Function(_Handle, int)
    >('GetWindow');
final _isIconic = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>('IsIconic');
final _isVisible = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'IsWindowVisible',
    );
final _showWindow = _user32
    .lookupFunction<Int32 Function(_Handle, Int32), int Function(_Handle, int)>(
      'ShowWindow',
    );
final _setForeground = _user32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'SetForegroundWindow',
    );
final _foreground = _user32
    .lookupFunction<_Handle Function(), _Handle Function()>(
      'GetForegroundWindow',
    );
final _className = _user32
    .lookupFunction<
      Int32 Function(_Handle, Pointer<Uint16>, Int32),
      int Function(_Handle, Pointer<Uint16>, int)
    >('GetClassNameW');
final _taskAlloc = DynamicLibrary.open('ole32.dll')
    .lookupFunction<_Handle Function(IntPtr), _Handle Function(int)>(
      'CoTaskMemAlloc',
    );
final _taskFree = DynamicLibrary.open('ole32.dll')
    .lookupFunction<Void Function(_Handle), void Function(_Handle)>(
      'CoTaskMemFree',
    );

const _extendedStyle = -20, _topmostStyle = 0x8;
const _above = 3, _owner = 4;
const _swRestore = 9;
const _overTopmost = -1, _underTopmost = -2;
const _noSizeNoMoveNoActivate = 0x13;

/// What Windows is asked about windows of the calling thread, and told: a stand-in in tests.
abstract interface class RaiseCalls {
  bool isVisible(int window);
  bool isMinimized(int window);
  void restore(int window);

  /// `SetForegroundWindow`: false when Windows refused it, and lit the window's button in the taskbar instead.
  bool setForeground(int window);

  /// The class of the window in front, or null when there is none.
  String? frontClass();

  bool isTopmost(int window);

  /// Whether a window that [window] owns, a dialog of its, is topmost.
  bool ownsTopmost(int window);

  /// Puts [window] over the topmost windows, or under them all and over the others: whether it was done. No window gets the keyboard by it.
  bool place(int window, {required bool topmost});
}

@visibleForTesting
RaiseCalls raiseCalls = const Win32RaiseCalls();

/// For a person's click on a notice, and for nothing else: an app that calls this by itself puts a window over somebody's work. On the
/// thread of [window].
///
/// Brings [window] back when it is minimized and asks Windows to put it in front with the keyboard. Windows refuses that in the click as a
/// rule and leaves the front with the window of its notices: then [window] is put over the other programs' windows, without the keyboard.
///
/// That last step is left out when the person has gone on to another window: when the one in front, before the first step or after the
/// refusal, is another program's. The one of Windows' notices is known by its class, `Windows.UI.Core.CoreWindow`, which Start and Search
/// have too. No window in front is taken for the same as Windows' own: Windows has none for a moment as the front changes, also while it
/// takes its notice away. Where Windows does grant the front, the window has it, also when the person has gone on: a click that an app
/// hears seconds late may be answered so.
///
/// A window that is hidden, 0, topmost or the owner of a topmost one stays where it is.
void raiseAfterClick(int window) {
  final calls = raiseCalls;
  if (window == 0 || !calls.isVisible(window)) return;
  final before = calls.frontClass();
  if (calls.isMinimized(window)) calls.restore(window);
  if (calls.setForeground(window)) return;
  if (isNoticesOwn(before) && isNoticesOwn(calls.frontClass())) {
    raiseWindow(window);
  }
}

/// Whether the window in front, of the class [name], is the one Windows shows its notices in, or there is none.
@visibleForTesting
bool isNoticesOwn(String? name) =>
    name == null || name == 'Windows.UI.Core.CoreWindow';

/// A program without the foreground may put a window over others' only by way of the topmost ones. Windows takes the windows it owns along
/// both ways, so one of those that is topmost would not be so after it.
@visibleForTesting
void raiseWindow(int window) {
  final calls = raiseCalls;
  if (calls.isTopmost(window) || calls.ownsTopmost(window)) return;
  if (!calls.place(window, topmost: true)) return;
  // Or it would lie over every program for good.
  if (!calls.place(window, topmost: false) || calls.isTopmost(window)) {
    calls.place(window, topmost: false);
  }
}

final class Win32RaiseCalls implements RaiseCalls {
  const Win32RaiseCalls();

  @override
  bool isVisible(int window) => _isVisible(_Handle.fromAddress(window)) != 0;

  @override
  bool isMinimized(int window) => _isIconic(_Handle.fromAddress(window)) != 0;

  @override
  void restore(int window) =>
      _showWindow(_Handle.fromAddress(window), _swRestore);

  @override
  bool setForeground(int window) =>
      _setForeground(_Handle.fromAddress(window)) != 0;

  @override
  String? frontClass() {
    final front = _foreground();
    if (front == nullptr) return null;
    const most = 256;
    final name = _taskAlloc(most * 2).cast<Uint16>();
    if (name == nullptr) return '';
    try {
      final length = _className(front, name, most);
      return String.fromCharCodes(name.asTypedList(length));
    } finally {
      _taskFree(name.cast());
    }
  }

  @override
  bool isTopmost(int window) =>
      _long(_Handle.fromAddress(window), _extendedStyle) & _topmostStyle != 0;

  @override
  bool ownsTopmost(int window) {
    // Windows keeps what a window owns above it. The order may change meanwhile, so the walk has an end of its own.
    var at = _related(_Handle.fromAddress(window), _above);
    for (var walked = 0; at != nullptr && walked < 10000; walked++) {
      if (isTopmost(at.address) && _isOwned(at, window)) return true;
      at = _related(at, _above);
    }
    return false;
  }

  bool _isOwned(_Handle window, int by) {
    var owner = _related(window, _owner);
    for (var walked = 0; owner != nullptr && walked < 100; walked++) {
      if (owner.address == by) return true;
      owner = _related(owner, _owner);
    }
    return false;
  }

  @override
  bool place(int window, {required bool topmost}) =>
      _place(
        _Handle.fromAddress(window),
        topmost ? _overTopmost : _underTopmost,
        0,
        0,
        0,
        0,
        _noSizeNoMoveNoActivate,
      ) !=
      0;
}
