import 'dart:ffi';
import 'dart:io';
import 'dart:typed_data';

import 'win32_files.dart' show withMemory, withWide;

// What writing a file whole asks of Windows: ReplaceFileW, a move that replaces nothing, a file made with another's access list, and
// how many names a file has. Every call here waits for the system, so none is made on the isolate of the window.
//
// That a call failed is known by what it returns. `GetLastError` after it can read 0, so nothing rests on the code alone.

typedef _Wide = Pointer<Uint16>;
typedef _Memory = Pointer<Uint8>;

final _kernel32 = DynamicLibrary.open('kernel32.dll');
final _advapi32 = DynamicLibrary.open('advapi32.dll');

final _replaceFile = _kernel32
    .lookupFunction<
      Int32 Function(_Wide, _Wide, _Wide, Uint32, Pointer<Void>, Pointer<Void>),
      int Function(_Wide, _Wide, _Wide, int, Pointer<Void>, Pointer<Void>)
    >('ReplaceFileW');
final _moveFile = _kernel32
    .lookupFunction<
      Int32 Function(_Wide, _Wide, Uint32),
      int Function(_Wide, _Wide, int)
    >('MoveFileExW');
final _createFile = _kernel32
    .lookupFunction<
      IntPtr Function(_Wide, Uint32, Uint32, _Memory, Uint32, Uint32, IntPtr),
      int Function(_Wide, int, int, _Memory, int, int, int)
    >('CreateFileW');
final _closeHandle = _kernel32
    .lookupFunction<Int32 Function(IntPtr), int Function(int)>('CloseHandle');
final _information = _kernel32
    .lookupFunction<
      Int32 Function(IntPtr, _Memory),
      int Function(int, _Memory)
    >('GetFileInformationByHandle');
final _getAttributes = _kernel32
    .lookupFunction<Uint32 Function(_Wide), int Function(_Wide)>(
      'GetFileAttributesW',
    );
final _setAttributes = _kernel32
    .lookupFunction<Int32 Function(_Wide, Uint32), int Function(_Wide, int)>(
      'SetFileAttributesW',
    );
final _lastError = _kernel32.lookupFunction<Uint32 Function(), int Function()>(
  'GetLastError',
);
final _getSecurity = _advapi32
    .lookupFunction<
      Int32 Function(_Wide, Uint32, _Memory, Uint32, Pointer<Uint32>),
      int Function(_Wide, int, _Memory, int, Pointer<Uint32>)
    >('GetFileSecurityW');

const _hidden = 0x2, _normal = 0x80, _noAttributes = 0xFFFFFFFF;
const _denied = 5, _genericFailure = 31;

/// The code a failure is told with: never the 0 that says there was none.
int told(int error) => error == 0 ? _genericFailure : error;

// Looked up and compiled before the call whose error it is asked for: in between, Dart may overwrite it.
void _ready() => _lastError();

// Past 260 characters a path is taken only in this form, which takes no `..` and no `/`.
T _withPath<T>(String path, T Function(_Wide wide) use) {
  var full = File(path).absolute.path.replaceAll('/', r'\');
  if (full.length >= 248 && !full.startsWith(r'\\?\')) {
    full = Uri.file(
      full,
      windows: true,
    ).normalizePath().toFilePath(windows: true);
    full = full.startsWith(r'\\')
        ? r'\\?\UNC'
              '${full.substring(1)}'
        : r'\\?\'
              '$full';
  }
  return withWide(full, use);
}

/// Puts the file at [source] in the place of the one at [target], which keeps its rights, attributes, streams and creation time, and
/// is at [backup] on the way. Tried again while a failure leaves [target] there and no [backup]. Null once done, else what
/// `GetLastError` says. [standIn] stands for the call: what it fails with, or null to make it.
int? replaceFile(
  String target,
  String source,
  String backup, [
  int? Function(String target, String source, String backup)? standIn,
]) {
  _ready();
  int? call() => _withPath(
    target,
    (to) => _withPath(
      source,
      (from) => _withPath(
        backup,
        (old) => _replaceFile(to, from, old, 0, nullptr, nullptr) != 0
            ? null
            : _lastError(),
      ),
    ),
  );
  for (var tries = 1; ; tries++) {
    final error = standIn?.call(target, source, backup) ?? call();
    if (error == null ||
        tries == 5 ||
        File(backup).existsSync() ||
        !File(target).existsSync()) {
      return error;
    }
    sleep(const Duration(milliseconds: 40));
  }
}

/// Moves [from] to [to] where nothing is there, and has it written through. Null once done, else what `GetLastError` says.
int? moveNew(String from, String to) {
  _ready();
  const writeThrough = 0x8;
  return _withPath(
    from,
    (old) => _withPath(
      to,
      (made) => _moveFile(old, made, writeThrough) != 0 ? null : _lastError(),
    ),
  );
}

void setHidden(String path, bool hidden) => _withPath(path, (wide) {
  final own = _getAttributes(wide);
  if (own == _noAttributes) return;
  final next = hidden ? own | _hidden : own & ~_hidden;
  _setAttributes(wide, next == 0 ? _normal : next);
});

/// Makes an empty, hidden file at [path] that grants what the one at [like] grants, from its first moment, and no more. Where its
/// volume keeps no access lists, the folder's own rights. Null once done, else what `GetLastError` says: 5 where the list of [like]
/// may not be read. [standIn] stands for all of it: what it fails with, or null to make the file.
int? createLike(String path, String like, [int? Function()? standIn]) {
  final stood = standIn?.call();
  if (stood != null) return stood;
  _ready();
  int? make(_Memory? descriptor) => withMemory(24, (attributes) {
    final given = descriptor != null;
    if (given) {
      // SE_DACL_PROTECTED in the descriptor's control word: nothing is added from the folder.
      descriptor[3] |= 0x10;
      // SECURITY_ATTRIBUTES: its length, the descriptor, and no handle for a child process.
      ByteData.sublistView(attributes.asTypedList(24))
        ..setUint32(0, 24, Endian.host)
        ..setUint64(8, descriptor.address, Endian.host)
        ..setUint32(16, 0, Endian.host);
    }
    const createNew = 1;
    return _withPath(path, (wide) {
      final handle = _createFile(
        wide,
        0,
        0,
        given ? attributes : nullptr,
        createNew,
        _hidden,
        0,
      );
      if (handle == -1) return _lastError();
      _closeHandle(handle);
      return null;
    });
  });
  const accessList = 0x4;
  return _withPath(
    like,
    (wide) => withMemory(4, (length) {
      final needed = length.cast<Uint32>();
      needed.value = 0;
      _getSecurity(wide, accessList, nullptr, 0, needed);
      final first = _lastError();
      if (needed.value == 0) {
        // No list to read, or one that was not read: denied, or no code to tell.
        return first == _denied || first == 0 ? first : make(null);
      }
      return withMemory(
        needed.value,
        (descriptor) =>
            _getSecurity(wide, accessList, descriptor, needed.value, needed) ==
                0
            ? _lastError()
            : make(descriptor),
      );
    }),
  );
}

/// The names the file at [path] has; null where that cannot be told.
int? linkCount(String path) => _withPath(path, (wide) {
  const shareAll = 7, openExisting = 3;
  final handle = _createFile(wide, 0, shareAll, nullptr, openExisting, 0, 0);
  if (handle == -1) return null;
  try {
    // BY_HANDLE_FILE_INFORMATION, whose nNumberOfLinks is at 40 of its 52 bytes.
    return withMemory(
      52,
      (answer) => _information(handle, answer) == 0
          ? null
          : ByteData.sublistView(answer.asTypedList(52))
                .getUint32(40, Endian.host),
    );
  } finally {
    _closeHandle(handle);
  }
});
