import 'dart:ffi';

import '../win32_memory.dart';
import 'login_start.dart';

typedef _Handle = Pointer<Void>;
typedef _Text = Pointer<Uint16>;

final _advapi32 = DynamicLibrary.open('advapi32.dll');
final _kernel32 = DynamicLibrary.open('kernel32.dll');
final _packageName = _kernel32
    .lookupFunction<
      Int32 Function(Pointer<Uint32>, _Text),
      int Function(Pointer<Uint32>, _Text)
    >('GetCurrentPackageFullName');
final _get = _advapi32
    .lookupFunction<
      Int32 Function(
        IntPtr,
        _Text,
        _Text,
        Uint32,
        _Handle,
        _Handle,
        Pointer<Uint32>,
      ),
      int Function(int, _Text, _Text, int, _Handle, _Handle, Pointer<Uint32>)
    >('RegGetValueW');
final _set = _advapi32
    .lookupFunction<
      Int32 Function(IntPtr, _Text, _Text, Uint32, _Handle, Uint32),
      int Function(int, _Text, _Text, int, _Handle, int)
    >('RegSetKeyValueW');
final _delete = _advapi32
    .lookupFunction<
      Int32 Function(IntPtr, _Text, _Text),
      int Function(int, _Text, _Text)
    >('RegDeleteKeyValueW');

// HKEY_CURRENT_USER.
const _person = 0x80000001 - 0x100000000;

/// Whether the app came as a package of Windows (MSIX): it writes to a registry of its own then, which no sign-in reads.
bool isPackaged() => withFixed(4, (length) {
  // APPMODEL_ERROR_NO_PACKAGE.
  return _packageName(length.cast(), nullptr) != 15700;
});

/// A value of the person's Run key.
final class Win32LoginStart implements LoginStartSystem {
  /// [run] and [approved] are the keys of Windows; a test has others.
  Win32LoginStart({
    required this.app,
    required String program,
    required String word,
    this.run = r'Software\Microsoft\Windows\CurrentVersion\Run',
    this.approved = r'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run',
  }) : command = '"$program" $word';

  final String app, command, run, approved;

  @override
  Future<LoginStartState> state() async {
    final value = _read(run, 0x2);
    if (value == null) return LoginStartState.off;
    // What the Task Manager and the settings keep of the person's word: an odd first byte is off, and nothing kept is on.
    final kept = _read(approved, 0x8);
    if (kept != null && kept.isNotEmpty && kept.first.isOdd) {
      return LoginStartState.offByPerson;
    }
    final text = [
      for (var at = 0; at + 1 < value.length; at += 2)
        value[at] | value[at + 1] << 8,
    ];
    final end = text.indexOf(0);
    return String.fromCharCodes(end < 0 ? text : text.take(end)) == command
        ? LoginStartState.on
        : LoginStartState.another;
  }

  // Null where there is no value, and empty for one that cannot be read. [kind] is what it has to be: RRF_RT_REG_SZ or RRF_RT_REG_BINARY.
  List<int>? _read(String key, int kind) => withText(
    key,
    (key) => withText(
      app,
      (name) => withFixed(4 + 2048, (memory) {
        final length = memory.cast<Uint32>()..value = 2048;
        final data = Pointer<Uint8>.fromAddress(memory.address + 4);
        final failed = _get(
          _person,
          key,
          name,
          kind,
          nullptr,
          data.cast(),
          length,
        );
        // ERROR_FILE_NOT_FOUND. One too long, or of another kind, is there and is not the app's.
        if (failed == 2) return null;
        return failed == 0 ? List.of(data.asTypedList(length.value)) : const [];
      }),
    ),
  );

  @override
  Future<void> set({required bool on}) async => withText(
    run,
    (key) => withText(app, (name) {
      if (!on) {
        _delete(_person, key, name);
        return;
      }
      // Windows runs no longer one.
      if (command.length > 260) return;
      withText(
        command,
        // REG_SZ, with the null at its end.
        (text) =>
            _set(_person, key, name, 1, text.cast(), (command.length + 1) * 2),
      );
    }),
  );

  @override
  Future<bool> begun() async => false;
}
