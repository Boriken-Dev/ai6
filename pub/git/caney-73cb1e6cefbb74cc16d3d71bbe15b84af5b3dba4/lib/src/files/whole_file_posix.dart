import 'dart:convert';
import 'dart:ffi';
import 'dart:io';
import 'dart:typed_data';

// What writing a file whole asks of Linux and macOS: a file its owner alone reads, what the file it replaces had, a second name
// where nothing is, and a folder flushed.

final _process = DynamicLibrary.process();

typedef _Bytes = Pointer<Uint8>;

final _allocate = _process
    .lookupFunction<_Bytes Function(IntPtr), _Bytes Function(int)>('malloc');
final _free = _process
    .lookupFunction<Void Function(_Bytes), void Function(_Bytes)>('free');
final _access = _process
    .lookupFunction<Int32 Function(_Bytes, Int32), int Function(_Bytes, int)>(
      'access',
    );

T _withMemory<T>(int bytes, T Function(_Bytes memory) use) {
  final memory = _allocate(bytes == 0 ? 1 : bytes);
  if (memory == nullptr) throw StateError('Out of memory.');
  try {
    return use(memory);
  } finally {
    _free(memory);
  }
}

T _withText<T>(List<int> text, T Function(_Bytes text) use) =>
    _withMemory(text.length + 1, (memory) {
      memory.asTypedList(text.length + 1)
        ..setAll(0, text)
        ..[text.length] = 0;
      return use(memory);
    });

T _withPath<T>(String path, T Function(_Bytes path) use) =>
    _withText(utf8.encode(path), use);

/// Whether anything is at [path], a device too.
bool posixExists(String path) => _withPath(path, (at) => _access(at, 0) == 0);

// Linux's statx, whose answer is laid out the same on every processor.
final _statx = _process
    .lookupFunction<
      Int32 Function(Int32, _Bytes, Int32, Uint32, _Bytes),
      int Function(int, _Bytes, int, int, _Bytes)
    >('statx');
// macOS' stat with 64-bit file numbers: its own name on x86-64, the only one on arm64.
final _stat = _process
    .lookupFunction<
      Int32 Function(_Bytes, _Bytes),
      int Function(_Bytes, _Bytes)
    >(_process.providesSymbol(r'stat$INODE64') ? r'stat$INODE64' : 'stat');

/// The owner, the group and the number of names of the file at [path], a link followed; null where the system does not say.
({int owner, int group, int names})? posixFacts(String path) => _withPath(
  path,
  (at) => _withMemory(256, (answer) {
    final fields = ByteData.sublistView(answer.asTypedList(256));
    int word(int offset) => fields.getUint32(offset, Endian.host);
    if (Platform.isMacOS) {
      if (_stat(at, answer) != 0) return null;
      return (
        owner: word(16),
        group: word(20),
        names: fields.getUint16(6, Endian.host),
      );
    }
    const atCurrentFolder = -100, basic = 0x7ff;
    if (_statx(atCurrentFolder, at, 0, basic, answer) != 0) return null;
    return (owner: word(20), group: word(24), names: word(16));
  }),
);

final _mkstemps = _process
    .lookupFunction<Int32 Function(_Bytes, Int32), int Function(_Bytes, int)>(
      'mkstemps',
    );
final _close = _process
    .lookupFunction<Int32 Function(Int32), int Function(int)>('close');

/// Makes an empty file at [template], whose name ends in `XXXXXX.tmp`, that its owner alone reads and writes from its first moment,
/// and answers its path with the `X` filled in. Null where it cannot be made.
String? createOwnersAlone(String template) {
  final name = utf8.encode(template);
  return _withText(name, (path) {
    final made = _mkstemps(path, '.tmp'.length);
    if (made < 0) return null;
    _close(made);
    // macOS: entries the folder hands down grant whatever the mode says.
    if (Platform.isMacOS) _clearList(path);
    return utf8.decode(path.asTypedList(name.length));
  });
}

/// Gives the file at [to] what the one at [from], whose `FileStat.mode` is [mode], has: its owner and group, its extended attributes
/// and access list, and its mode. False where something of that cannot be given, with [to] read by no more than may read [from].
bool keepPosix(String from, String to, int mode) {
  final had = posixFacts(from);
  if (had == null) return false;
  return _withPath(
    from,
    (old) => _withPath(to, (made) {
      // First: a file whose owner or group cannot be given stays its own owner's alone.
      if (_chown(made, had.owner, had.group) != 0) return false;
      if (Platform.isMacOS) {
        // COPYFILE_STAT and COPYFILE_XATTR: mode, times, flags and extended attributes. The access list after: COPYFILE_ACL would
        // leave out the entries the old file got from a folder.
        return _copyFile(old, made, nullptr, 6) == 0 && _keepList(old, made);
      }
      // The mode last: a change of owner clears bits of it.
      return _keepAttributes(old, made) && _chmod(made, mode & 0xFFF) == 0;
    }),
  );
}

final _copyFile = _process
    .lookupFunction<
      Int32 Function(_Bytes, _Bytes, Pointer<Void>, Uint32),
      int Function(_Bytes, _Bytes, Pointer<Void>, int)
    >('copyfile');
final _chmod = _process
    .lookupFunction<Int32 Function(_Bytes, Uint32), int Function(_Bytes, int)>(
      'chmod',
    );
final _chown = _process
    .lookupFunction<
      Int32 Function(_Bytes, Uint32, Uint32),
      int Function(_Bytes, int, int)
    >('chown');

final _listInit = _process
    .lookupFunction<Pointer<Void> Function(Int32), Pointer<Void> Function(int)>(
      'acl_init',
    );
final _listSet = _process
    .lookupFunction<
      Int32 Function(_Bytes, Int32, Pointer<Void>),
      int Function(_Bytes, int, Pointer<Void>)
    >('acl_set_file');
final _listGet = _process
    .lookupFunction<
      Pointer<Void> Function(_Bytes, Int32),
      Pointer<Void> Function(_Bytes, int)
    >('acl_get_file');
final _listFree = _process
    .lookupFunction<Int32 Function(Pointer<Void>), int Function(Pointer<Void>)>(
      'acl_free',
    );

// ACL_TYPE_EXTENDED, the access lists macOS has.
const _extended = 0x100;

/// Takes away the access list of the file at [path], on macOS.
void clearAccessList(String path) => _withPath(path, _clearList);

void _clearList(_Bytes file) {
  final empty = _listInit(0);
  if (empty == nullptr) return;
  _listSet(file, _extended, empty);
  _listFree(empty);
}

// Gives [to] the access list of [from] as it is, or none where that one has none.
bool _keepList(_Bytes from, _Bytes to) {
  final had = _listGet(from, _extended);
  final list = had == nullptr ? _listInit(0) : had;
  if (list == nullptr) return false;
  final set = _listSet(to, _extended, list) == 0;
  _listFree(list);
  if (set || had != nullptr) return set;
  // A volume that keeps no lists takes none: right only where [to] has none either.
  final left = _listGet(to, _extended);
  if (left == nullptr) return true;
  _listFree(left);
  return false;
}

final _list = _process
    .lookupFunction<
      IntPtr Function(_Bytes, _Bytes, IntPtr),
      int Function(_Bytes, _Bytes, int)
    >('listxattr');
final _get = _process
    .lookupFunction<
      IntPtr Function(_Bytes, _Bytes, _Bytes, IntPtr),
      int Function(_Bytes, _Bytes, _Bytes, int)
    >('getxattr');
final _set = _process
    .lookupFunction<
      Int32 Function(_Bytes, _Bytes, _Bytes, IntPtr, Int32),
      int Function(_Bytes, _Bytes, _Bytes, int, int)
    >('setxattr');
final _remove = _process
    .lookupFunction<
      Int32 Function(_Bytes, _Bytes),
      int Function(_Bytes, _Bytes)
    >('removexattr');

// What the system answers into memory of the size it first asks for; null when it does not.
Uint8List? _read(int Function(_Bytes into, int size) call) {
  final size = call(nullptr, 0);
  if (size < 0) return null;
  return _withMemory(size, (into) {
    final got = call(into, size);
    return got < 0 ? null : Uint8List.fromList(into.asTypedList(got));
  });
}

// Linux's extended attributes, among them the access list; false where one of them cannot be given.
bool _keepAttributes(_Bytes from, _Bytes to) {
  const accessList = 'system.posix_acl_access';
  var listed = false;
  // A system that keeps no attributes has none to give.
  final names = _read((into, size) => _list(from, into, size)) ?? Uint8List(0);
  // Names one after another, each ended by a zero.
  var start = 0;
  for (var end = 0; end < names.length; end++) {
    if (names[end] != 0) continue;
    final text = Uint8List.sublistView(names, start, end);
    start = end + 1;
    listed = listed || utf8.decode(text, allowMalformed: true) == accessList;
    final given = _withText(text, (name) {
      final value = _read((into, size) => _get(from, name, into, size));
      if (value == null) return false;
      return _withMemory(value.length, (memory) {
        memory.asTypedList(value.length).setAll(0, value);
        return _set(to, name, memory, value.length, 0) == 0;
      });
    });
    if (!given) return false;
  }
  if (listed) return true;
  // One the folder handed down, which the old file does not have.
  return _withText(utf8.encode(accessList), (name) {
    _remove(to, name);
    return _get(to, name, nullptr, 0) < 0;
  });
}

final _link = _process
    .lookupFunction<
      Int32 Function(_Bytes, _Bytes),
      int Function(_Bytes, _Bytes)
    >('link');

/// Gives the file at [from] the name [to] as well, where nothing is there. False where it does not.
bool linkNew(String from, String to) =>
    _withPath(from, (old) => _withPath(to, (made) => _link(old, made) == 0));

final _openFolder = _process
    .lookupFunction<
      Pointer<Void> Function(_Bytes),
      Pointer<Void> Function(_Bytes)
    >('opendir');
final _folderNumber = _process
    .lookupFunction<Int32 Function(Pointer<Void>), int Function(Pointer<Void>)>(
      'dirfd',
    );
final _closeFolder = _process
    .lookupFunction<Int32 Function(Pointer<Void>), int Function(Pointer<Void>)>(
      'closedir',
    );
final _sync = _process.lookupFunction<Int32 Function(Int32), int Function(int)>(
  'fsync',
);

/// Has a change of the names in [folder] reach the disk, where the system lets the folder be opened.
void flushFolder(String folder) => _withPath(folder, (path) {
  final open = _openFolder(path);
  if (open == nullptr) return;
  _sync(_folderNumber(open));
  _closeFolder(open);
});
