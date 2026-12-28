import 'dart:ffi';
import 'dart:io' show pid;

import '../win32_memory.dart';

final _user32 = DynamicLibrary.open('user32.dll');
final _foreground = _user32
    .lookupFunction<Pointer<Void> Function(), Pointer<Void> Function()>(
      'GetForegroundWindow',
    );
final _processOf = _user32
    .lookupFunction<
      Uint32 Function(Pointer<Void>, Pointer<Uint32>),
      int Function(Pointer<Void>, Pointer<Uint32>)
    >('GetWindowThreadProcessId');

/// Whether the foreground window belongs to this process, including native dialogs.
/// Null if there is no foreground window or it went away during the query.
bool? ownsForegroundWindow() {
  final window = _foreground();
  if (window == nullptr) return null;
  return withFixed(sizeOf<Uint32>(), (memory) {
    final process = memory.cast<Uint32>();
    if (_processOf(window, process) == 0) return null;
    return process.value == pid;
  });
}
