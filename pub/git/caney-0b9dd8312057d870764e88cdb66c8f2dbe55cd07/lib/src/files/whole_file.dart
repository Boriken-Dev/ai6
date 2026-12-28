import 'dart:convert';
import 'dart:io';
import 'dart:isolate';
import 'dart:math';
import 'dart:typed_data';

import 'package:flutter/foundation.dart' show visibleForTesting;

import '../windows/app_end.dart';
import 'whole_file_posix.dart';
import 'whole_file_win32.dart';

/// What a test puts in the place of what the system does. A save given one runs on the caller's isolate, unless it is [slow].
@visibleForTesting
class SaveStandIns {
  const SaveStandIns({
    this.slow,
    this.resolving,
    this.create,
    this.made,
    this.partWay,
    this.cannotGive = false,
    this.replace,
    this.flushed,
  });

  /// A share that takes this long to answer.
  final Duration? slow;

  /// Awaited before a path is resolved.
  final Future<void> Function(String path)? resolving;

  /// For making the file beside on Windows: what `GetLastError` says after it fails, or null to make it.
  final int? Function()? create;

  /// Given the file beside once it is made, before anything of the chosen file's is.
  final void Function(String beside)? made;

  /// Called once `bytes` bytes of a write are written: throws what a full disk or a lost share would, or lets the write go on.
  final ({int bytes, void Function() fail})? partWay;

  /// The file beside cannot be given the chosen one's owner or rights.
  final bool cannotGive;

  /// For `ReplaceFileW`: what `GetLastError` says after it fails, or null to make the call.
  final int? Function(String target, String source, String backup)? replace;

  /// Given a folder once it is flushed.
  final void Function(String folder)? flushed;
}

/// The systems a file is replaced whole on; on the others it is written as `dart:io` writes it.
final bool replacesWhole =
    Platform.isWindows || Platform.isLinux || Platform.isMacOS;

/// Has an app that ends wait for [write], as long as it waits for anything that must finish.
Future<T> waitedForAtEnd<T>(Future<T> write) {
  Future<void> work() => write.then<void>((_) {}, onError: (_) {});
  appEnd.add(work);
  return write.whenComplete(() => appEnd.remove(work));
}

/// Makes [bytes] the file at [path], or the file a link there points at. A write that fails throws a [FileSystemException].
Future<void> writeWhole(String path, Uint8List bytes, [SaveStandIns? stand]) =>
    replacesWhole
    ? waitedForAtEnd(
        _inTurn(
          path,
          stand,
          () => _onItsOwn(stand, _saving(path, bytes, stand)),
        ),
      )
    : File(path).writeAsBytes(bytes);

/// Makes [bytes] a new file in [folder], which is made when it is not there, and answers its path: [name], or `name (2).ext` and so
/// on, the first that nothing has once all of the bytes are there.
Future<String> writeWholeNew(
  String folder,
  String name,
  Uint8List bytes, [
  SaveStandIns? stand,
]) {
  final saved = _writeNew(folder, name, bytes, stand);
  return replacesWhole ? waitedForAtEnd(saved) : saved;
}

Future<String> _writeNew(
  String folder,
  String name,
  Uint8List bytes,
  SaveStandIns? stand,
) async {
  final directory = (await Directory(folder).create(recursive: true)).path;
  if (replacesWhole) {
    return _onItsOwn(stand, _savingNew(directory, name, bytes, stand));
  }
  for (final path in _numbered(directory, name)) {
    try {
      await File(path).create(exclusive: true);
    } on PathExistsException {
      continue;
    }
    await File(path).writeAsBytes(bytes);
    return path;
  }
  throw FileSystemException('no free name for the file', _in(directory, name));
}

// The whole of a save runs on an isolate of its own, since a share can take long over any call. What is sent there is made by the two
// functions below, so that it holds what they are given and no more.
Future<T> _onItsOwn<T>(SaveStandIns? stand, T Function() save) =>
    stand == null || stand.slow != null ? Isolate.run(save) : Future.sync(save);

void Function() _saving(String path, Uint8List bytes, SaveStandIns? stand) =>
    () => _save(path, bytes, stand);

String Function() _savingNew(
  String folder,
  String name,
  Uint8List bytes,
  SaveStandIns? stand,
) =>
    () => _saveNew(folder, name, bytes, stand);

final _writing = <String, Future<void>>{};
Future<Set<String>>? _asked;

// How long the resolving of a path is waited for.
const _resolvingLimit = Duration(seconds: 3);

// Two writes of one file at once fail each other on Windows, and mix where written in place.
Future<void> _inTurn(
  String path,
  SaveStandIns? stand,
  Future<void> Function() write,
) {
  // Queued as typed and as resolved, so that a path resolved too late still meets an earlier save of it.
  final typed = _key(path);
  final names = _fileOf(path, stand)
      .then((file) => {typed, file})
      .timeout(_resolvingLimit, onTimeout: () => {typed});
  final before = _asked;
  final found = before == null
      ? names
      : before.then((_) => names, onError: (_) => names);
  _asked = found;
  return found.then((names) {
    if (identical(_asked, found)) _asked = null;
    final running = [for (final name in names) ?_writing[name]];
    final now = running.isEmpty
        ? write()
        : Future.wait(running).then((_) => write(), onError: (_) => write());
    for (final name in names) {
      _writing[name] = now;
    }
    return now.whenComplete(
      () => _writing.removeWhere((_, last) => identical(last, now)),
    );
  });
}

// The file [path] means: where its links lead, in the folder as the system names it.
Future<String> _fileOf(String path, SaveStandIns? stand) async {
  await stand?.resolving?.call(path);
  try {
    return _key(await File(path).resolveSymbolicLinks());
  } on FileSystemException {
    try {
      final folder = await File(path).parent.resolveSymbolicLinks();
      return _key(_in(folder, _nameOf(path)));
    } on FileSystemException {
      return _key(path);
    }
  }
}

String _key(String file) => Platform.isLinux ? file : file.toLowerCase();

void _save(String path, Uint8List bytes, SaveStandIns? stand) {
  if (stand?.slow case final wait?) sleep(wait);
  try {
    final link = FileSystemEntity.isLinkSync(path);
    final stat = FileStat.statSync(path);
    // Dart says a device is not found.
    final there =
        stat.type != FileSystemEntityType.notFound ||
        (!Platform.isWindows && posixExists(path));
    if (there && stat.type != FileSystemEntityType.file) {
      return File(path).writeAsBytesSync(bytes);
    }
    var target = path;
    if (there || link) {
      // Opened as a write would open it, through any link: what the system or the file refuses is refused here too. A link to
      // nothing has its file made by this.
      File(path).openSync(mode: FileMode.writeOnlyAppend).closeSync();
      if (link) {
        final found = _behind(path);
        if (found == null) return File(path).writeAsBytesSync(bytes);
        target = found;
      }
    }
    if (there) return _over(path, target, stat.mode, bytes, stand);
    // The empty file that a link to nothing has just had made.
    if (link && File(target).lengthSync() == 0) File(target).deleteSync();
    _new(path, File(target).parent.path, [target], bytes, stand);
  } on FileSystemException catch (error) {
    if (error.path == path) rethrow;
    throw FileSystemException(error.message, path, error.osError);
  }
}

String _saveNew(
  String folder,
  String name,
  Uint8List bytes,
  SaveStandIns? stand,
) {
  final wanted = _in(folder, name);
  try {
    return _new(null, folder, _numbered(folder, name), bytes, stand);
  } on FileSystemException catch (error) {
    if (error.path == wanted) rethrow;
    throw FileSystemException(error.message, wanted, error.osError);
  }
}

// The regular file the link at [path] leads to, as the system names it; null where it names none.
String? _behind(String path) {
  try {
    final file = File(path).resolveSymbolicLinksSync();
    final type = FileStat.statSync(file).type;
    return type == FileSystemEntityType.file ? file : null;
  } on FileSystemException {
    return null;
  }
}

Iterable<String> _numbered(String folder, String name) sync* {
  final dot = name.lastIndexOf('.');
  final stem = dot > 0 ? name.substring(0, dot) : name;
  final extension = dot > 0 ? name.substring(dot) : '';
  yield _in(folder, name);
  for (var number = 2; number < 100000; number++) {
    yield _in(folder, '$stem ($number)$extension');
  }
}

// Makes [bytes] the first of [targets], all in [folder], that nothing has, and answers it. A failure in place is told of [path], or
// of the target where that is null.
String _new(
  String? path,
  String folder,
  Iterable<String> targets,
  Uint8List bytes,
  SaveStandIns? stand,
) {
  var beside = _make(() => _plainFile(folder));
  try {
    if (beside != null) {
      stand?.made?.call(beside);
      if (Platform.isWindows) setHidden(beside, true);
      _write(beside, bytes, stand);
      if (Platform.isWindows) setHidden(beside, false);
    }
    FileSystemException? taken;
    for (final target in targets) {
      try {
        if (beside != null && _moveThere(beside, target)) {
          _flush(target, stand);
          return target;
        }
        // Where it cannot be moved there, the name is taken and written in place.
        File(target).createSync(exclusive: true);
      } on PathExistsException catch (error) {
        taken = error;
        continue;
      }
      // From here the one beside is `_inPlace`'s to remove or keep.
      final copy = beside;
      beside = null;
      var written = false;
      try {
        _inPlace(path ?? target, target, bytes, copy, stand);
        written = true;
      } finally {
        if (!written) _drop(target);
      }
      return target;
    }
    throw taken!;
  } catch (_) {
    if (beside != null) _drop(beside);
    rethrow;
  }
}

// A file is at [target], with `FileStat.mode` [mode].
void _over(
  String path,
  String target,
  int mode,
  Uint8List bytes,
  SaveStandIns? stand,
) {
  final names = Platform.isWindows
      ? linkCount(target)
      : posixFacts(target)?.names;
  // Null where they cannot be counted: there may be others.
  var replace = stand?.cannotGive != true && names == 1;
  final beside = _make(() => _fileForItsOwner(target, stand));
  if (beside == null) return _inPlace(path, target, bytes, null, stand);
  try {
    stand?.made?.call(beside);
    if (replace && !Platform.isWindows) {
      replace = keepPosix(target, beside, mode);
    }
    _write(beside, bytes, stand);
    // macOS' copyfile brought the old file's times along, and writing nothing leaves them.
    if (replace && Platform.isMacOS && bytes.isEmpty) {
      File(beside).setLastModifiedSync(DateTime.now());
    }
  } catch (_) {
    _drop(beside);
    rethrow;
  }
  if (replace && _replace(path, target, beside, stand)) return;
  _inPlace(path, target, bytes, beside, stand);
}

// Whether [beside] is now the file at [target]. False where it does not take that one's place, with both as they were. Where it
// throws, it has seen to [beside].
bool _replace(String path, String target, String beside, SaveStandIns? stand) {
  if (!Platform.isWindows) {
    try {
      File(beside).renameSync(target);
    } on FileSystemException {
      return false;
    }
    _flush(target, stand);
    return true;
  }
  setHidden(beside, false);
  final backup = _named(
    File(target).parent.path,
    _nameOf(target),
    _numberOf(beside),
    'old',
  );
  final error = replaceFile(target, beside, backup, stand?.replace);
  if (error == null) {
    _drop(backup);
    return true;
  }
  // Its code can read as none at all, so what is on the disk now says what happened.
  final failed = OSError('', told(error));
  if (File(backup).existsSync()) {
    for (var tries = 1; tries <= 5; tries++) {
      if (moveNew(backup, target) == null) {
        _drop(beside);
        throw FileSystemException('Cannot replace file', path, failed);
      }
      sleep(const Duration(milliseconds: 40));
    }
  } else if (File(target).existsSync()) {
    return false;
  } else if (moveNew(beside, target) == null) {
    return true;
  }
  final old = File(backup).existsSync() ? backup : '$target or $backup';
  setHidden(backup, false);
  final kept = _keep(beside, target);
  throw FileSystemException(
    'Cannot replace file: the old one is in $old, the new one in $kept',
    path,
    failed,
  );
}

// Whether [beside] is now at [target], where nothing was. False where it cannot be moved there; on Windows, a
// [PathExistsException] where something is there.
bool _moveThere(String beside, String target) {
  if (Platform.isWindows) {
    final error = moveNew(beside, target);
    if (error == null) return true;
    if (FileSystemEntity.typeSync(target, followLinks: false) !=
        FileSystemEntityType.notFound) {
      throw PathExistsException(
        target,
        OSError('', told(error)),
        'Cannot make file',
      );
    }
    return false;
  }
  // Refused where something is there, and on a volume without hard links: the caller finds out which.
  if (!linkNew(beside, target)) return false;
  try {
    File(beside).deleteSync();
    return true;
  } on FileSystemException {
    if (!File(beside).existsSync()) return true;
    // With two names every later save would write the file in place: the new one is taken back, where it can be.
    _drop(target);
    return File(target).existsSync();
  }
}

// Writes [target] where it is; [beside], if any, holds all of [bytes] already.
void _inPlace(
  String path,
  String target,
  Uint8List bytes,
  String? beside,
  SaveStandIns? stand,
) {
  final RandomAccessFile file;
  try {
    file = File(target).openSync(mode: FileMode.writeOnlyAppend);
  } on FileSystemException {
    if (beside != null) _drop(beside);
    rethrow;
  }
  final kept = beside == null ? null : _keep(beside, target);
  // A cleaner or a scanner can take it, and nothing is written over with no whole copy left.
  if (kept != null && !File(kept).existsSync()) {
    file.closeSync();
    throw FileSystemException(
      'The new contents were removed before they were written',
      path,
    );
  }
  try {
    try {
      if (kept != null) _flush(kept, stand);
      file.setPositionSync(0);
      _fill(file, bytes, stand);
      // After the bytes: a file cut first is empty when writing them fails.
      file.truncateSync(bytes.length);
      file.flushSync();
    } finally {
      file.closeSync();
    }
  } on FileSystemException catch (error) {
    if (kept == null) rethrow;
    throw FileSystemException(
      '${error.message}: the whole new contents are in $kept',
      path,
      error.osError,
    );
  }
  if (kept != null) _drop(kept);
}

void _write(String file, Uint8List bytes, SaveStandIns? stand) {
  final open = File(file).openSync(mode: FileMode.writeOnlyAppend);
  try {
    _fill(open, bytes, stand);
    open.flushSync();
  } finally {
    open.closeSync();
  }
}

void _fill(RandomAccessFile file, Uint8List bytes, SaveStandIns? stand) {
  final failure = stand?.partWay;
  if (failure == null) return file.writeFromSync(bytes);
  final first = min(failure.bytes, bytes.length);
  file.writeFromSync(bytes, 0, first);
  failure.fail();
  file.writeFromSync(bytes, first);
}

// Removes [file]. Where Windows will not, it is emptied where that can be, and hidden.
void _drop(String file) {
  for (var tries = 1; ; tries++) {
    try {
      return File(file).deleteSync();
    } on FileSystemException catch (error) {
      if (!File(file).existsSync()) return;
      if (Platform.isMacOS && tries == 1) {
        // The access list it was given may deny its removal.
        clearAccessList(file);
        continue;
      }
      if (!Platform.isWindows) return;
      if (tries == 20) break;
      // Denied by the access list it was given.
      if (tries == 1 && error.osError?.errorCode == 5) _empty(file);
      // A scanner holds a new file for a moment.
      sleep(const Duration(milliseconds: 50));
    }
  }
  setHidden(file, true);
}

void _empty(String file) {
  try {
    final open = File(file).openSync(mode: FileMode.writeOnlyAppend);
    try {
      open.truncateSync(0);
    } finally {
      open.closeSync();
    }
  } on FileSystemException {
    // It stays as it is.
  }
}

// Leaves [beside] under a name that says whose it is and is not hidden. The path it has then.
String _keep(String beside, String target) {
  final name = _named(
    File(target).parent.path,
    _nameOf(target),
    _numberOf(beside),
    'new',
  );
  if (Platform.isWindows) setHidden(beside, false);
  try {
    File(beside).renameSync(name);
    return name;
  } on FileSystemException {
    return beside;
  }
}

// `<name>.caney-<number>.<ending>` in [folder], [name] cut where it would be too long. With no name it is hidden by its dot, and
// fits wherever a name does.
String _named(String folder, String name, String number, String ending) {
  final kept = name.runes.toList();
  while (utf8.encode(String.fromCharCodes(kept)).length > 220) {
    kept.removeLast();
  }
  return _in(folder, '${String.fromCharCodes(kept)}.caney-$number.$ending');
}

String _numberOf(String beside) => beside.substring(
  beside.lastIndexOf('.caney-') + 7,
  beside.length - '.tmp'.length,
);

final _random = Random.secure();

String _randomNumber() => [
  for (var i = 0; i < 4; i++)
    _random.nextInt(0x10000).toRadixString(16).padLeft(4, '0'),
].join();

void _flush(String file, SaveStandIns? stand) {
  // Windows is asked to write a move through, and has no call for a folder.
  if (Platform.isWindows) return;
  final folder = File(file).parent.path;
  flushFolder(folder);
  stand?.flushed?.call(folder);
}

// Not through `Uri.file`, which refuses names that a system may take.
String _nameOf(String path) => path.substring(
  path.lastIndexOf(Platform.isWindows ? RegExp(r'[\\/]') : '/') + 1,
);

String _in(String folder, String name) =>
    folder.endsWith('/') || folder.endsWith(Platform.pathSeparator)
    ? '$folder$name'
    : '$folder${Platform.pathSeparator}$name';

// What [make] answers; null where no file can be made beside the chosen one.
String? _make(String Function() make) {
  try {
    return make();
  } on FileSystemException catch (error) {
    if (_cannotMake.contains(error.osError?.errorCode)) return null;
    rethrow;
  }
}

// A new, empty file in [folder], with the rights any new file there has.
String _plainFile(String folder) {
  for (var tries = 1; ; tries++) {
    final path = _named(folder, '', _randomNumber(), 'tmp');
    try {
      File(path).createSync(exclusive: true);
      return path;
    } on PathExistsException {
      if (tries == 10) rethrow;
    }
  }
}

// A new, empty file beside [target] that no more may read than may read that one, from its first moment.
String _fileForItsOwner(String target, SaveStandIns? stand) {
  final folder = File(target).parent.path;
  if (!Platform.isWindows) {
    final made = createOwnersAlone(_named(folder, '', 'XXXXXX', 'tmp'));
    if (made != null) return made;
    // Asked again of `dart:io`, whose failure says why.
    File(_plainFile(folder)).deleteSync();
    throw FileSystemException('Cannot make a file beside', target);
  }
  for (var tries = 1; ; tries++) {
    final path = _named(folder, '', _randomNumber(), 'tmp');
    final error = createLike(path, target, stand?.create);
    if (error == null) return path;
    // ERROR_FILE_EXISTS: another name. No code at all: asked again.
    if (tries == 5 || (error != 80 && error != 0)) {
      throw FileSystemException('Cannot make file', path, OSError('', error));
    }
  }
}

// The errors that say a file cannot be made here. A full disk and a share that goes are none of them.
final Set<int> _cannotMake = Platform.isWindows
    // No code at all, invalid function, no such file or path, denied, not supported, cannot make, invalid parameter or name or
    // path name, too long.
    ? const {0, 1, 2, 3, 5, 50, 82, 87, 123, 161, 206}
    // EPERM, ENOENT, EACCES, ENOTDIR, EINVAL, EROFS, ENAMETOOLONG, ENOSYS, ENOTSUP and EOPNOTSUPP, as Linux and macOS number them.
    : {
        1,
        2,
        13,
        20,
        22,
        30,
        if (Platform.isMacOS) ...[45, 63, 78, 102] else ...[36, 38, 95],
      };
