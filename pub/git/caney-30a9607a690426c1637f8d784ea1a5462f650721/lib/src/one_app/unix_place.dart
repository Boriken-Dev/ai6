import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';

import 'package:cabuya/cabuya.dart';

import '../link/channel.dart';
import 'place.dart';

/// A locked file and a socket beside it, in a folder that nobody else may open. The kernel lets go of the lock as the process ends, in whatever
/// way; the socket's file may stay, and whoever has the lock may clear it.
final class UnixPlace implements AppPlace {
  UnixPlace(this.folder, this.name, {this.renewal = const Duration(hours: 1)});

  final String? folder;
  final String name;

  /// How often the files are given new times: a system clears what is old in such a folder, after 6 hours on Linux and 3 days on macOS.
  final Duration renewal;
  RandomAccessFile? _file;

  // By their sockets. The file is held here, since one that nobody holds is closed as garbage, and its lock ends with it. And the kernel gives
  // a lock to the process: a second try in it would get it too, and closing that one's file would end the first's.
  static final _mine = <String, RandomAccessFile>{};

  // The room for a socket's path: 104 bytes on macOS, 108 on Linux, with the end.
  static const _longest = 103;

  // Half the name is enough to tell the apps of one person apart, and leaves room for the folder.
  String get _short => '$folder/caney-${name.substring(0, 16)}';
  String get _socket => _short;
  String get _lock => '$_short.lock';

  @override
  Future<Attempt> attempt() async {
    final folder = this.folder;
    if (folder == null || folder.isEmpty) {
      return const PlaceMissing('No XDG_RUNTIME_DIR.');
    }
    final stat = FileStat.statSync(folder);
    if (stat.type != FileSystemEntityType.directory || stat.mode & 0x3F != 0) {
      return const PlaceMissing(
        'The folder for running programs is not there, or others may open it.',
      );
    }
    if (utf8.encode(_socket).length > _longest) {
      return const PlaceMissing('The path of the socket would be too long.');
    }
    if (_mine.containsKey(_socket)) return _reach();
    final file = _file ??= _open();
    if (file == null) {
      if (FileSystemEntity.typeSync(_lock) != FileSystemEntityType.notFound) {
        return _clearLeft() ? const PlaceBusy() : const PlaceDenied();
      }
      // Another start may have cleared it since: only what fails again cannot be made.
      return (_file = _open()) == null
          ? const PlaceMissing('The file to lock could not be made.')
          : const PlaceBusy();
    }
    try {
      file.lockSync();
    } on FileSystemException {
      return _reach();
    }
    if (!_isStillThere(file)) {
      _letGo();
      return const PlaceBusy();
    }
    // A later start reads there how long this one has been the first.
    _renew(_lock);
    final address = InternetAddress(_socket, type: InternetAddressType.unix);
    final ServerSocket server;
    try {
      if (FileSystemEntity.typeSync(_socket) != FileSystemEntityType.notFound) {
        File(_socket).deleteSync();
      }
      server = await ServerSocket.bind(address, 0);
    } on IOException {
      _letGo();
      return const PlaceMissing('The socket could not be made.');
    }
    _mine[_socket] = file;
    final renewing = Timer.periodic(renewal, (_) {
      _renew(_lock);
      _renew(_socket);
    });
    return PlaceTaken(server.map(SocketChannel.new), () async {
      renewing.cancel();
      await server.close();
      _mine.remove(_socket);
      _letGo();
    });
  }

  RandomAccessFile? _open() {
    try {
      return File(_lock).openSync(mode: FileMode.append);
    } on FileSystemException {
      return null;
    }
  }

  /// Whether [file], which this start has locked, is the one at its path. [_clearLeft] of another start may have deleted it before the lock, and
  /// whoever comes next locks the new one. Dart tells no file by its number, so a length nobody else gives it does.
  bool _isStillThere(RandomAccessFile file) {
    final length = 1 + Random.secure().nextInt(1 << 20);
    try {
      file.truncateSync(length);
      return FileStat.statSync(_lock).size == length;
    } on FileSystemException {
      return false;
    }
  }

  /// Deletes the file to lock that this start may not write, such as of a start as root, where nobody holds it any more: whether it may be asked for
  /// again. One start at a time does it, or a slow one would delete the file that the next first has locked.
  bool _clearLeft() {
    RandomAccessFile? turn, left;
    try {
      turn = File('$_lock.clear').openSync(mode: FileMode.append);
      try {
        turn.lockSync();
      } on FileSystemException {
        // Another start is at it.
        return true;
      }
      if (_open() case final cleared?) {
        cleared.closeSync();
        return true;
      }
      left = File(_lock).openSync();
      // Kept until it is deleted: a start that may write it has to find it locked, or gone.
      left.lockSync(FileLock.shared);
      File(_lock).deleteSync();
      return true;
    } on FileSystemException {
      return false;
    } finally {
      left?.closeSync();
      turn?.closeSync();
    }
  }

  void _renew(String path) {
    final now = DateTime.now();
    try {
      File(path)
        ..setLastAccessedSync(now)
        ..setLastModifiedSync(now);
    } on FileSystemException {
      // It is gone, and this start is still the first of those that came before.
    }
  }

  Future<Attempt> _reach() async {
    try {
      final socket = await Socket.connect(
        InternetAddress(_socket, type: InternetAddressType.unix),
        0,
      );
      _letGo();
      final lock = FileStat.statSync(_lock);
      return PlaceHeld(
        SocketChannel(socket),
        since: lock.type == FileSystemEntityType.notFound
            ? null
            : lock.modified,
      );
    } on SocketException catch (error) {
      // EACCES: a socket of root's, made beside this person's own file to lock.
      return error.osError?.errorCode == 13
          ? const PlaceDenied()
          : const PlaceBusy();
    } on IOException {
      return const PlaceBusy();
    }
  }

  void _letGo() {
    _file?.closeSync();
    _file = null;
  }
}

/// The largest message a link of one app sends: its frames are 16 KB.
const placeMessage = 64 * 1024;

const placeLimits = MuxLimits(
  window: 256 * 1024,
  maxWindow: 256 * 1024,
  maxFrame: 16 * 1024,
);

/// Whole messages over a socket: each has its length before it, in four bytes.
final class SocketChannel implements LinkChannel, ChannelTerms {
  SocketChannel(this._socket) {
    _socket.done.catchError((Object _) {});
    _socket.listen(
      _read,
      onError: (Object _) => _end(),
      onDone: _end,
      cancelOnError: true,
    );
  }

  final Socket _socket;
  final _incoming = StreamController<Uint8List>();
  final _held = BytesBuilder(copy: false);
  bool _ended = false;

  @override
  MuxLimits get limits => placeLimits;

  @override
  void begin({required bool first}) {}

  @override
  Stream<Uint8List> get incoming => _incoming.stream;

  void _read(Uint8List bytes) {
    _held.add(bytes);
    if (_held.length < 4) return;
    final all = _held.takeBytes();
    final view = ByteData.sublistView(all);
    var at = 0;
    while (all.length - at >= 4) {
      final length = view.getUint32(at);
      if (length == 0 || length > placeMessage) return _end();
      if (all.length - at - 4 < length) break;
      _incoming.add(Uint8List.sublistView(all, at + 4, at + 4 + length));
      at += 4 + length;
    }
    if (at < all.length) _held.add(Uint8List.sublistView(all, at));
  }

  void _end() {
    if (_ended) return;
    _ended = true;
    _socket.destroy();
    unawaited(_incoming.close());
  }

  @override
  Future<void> send(Uint8List bytes) async {
    if (_ended) throw const StreamEnded('link-lost');
    _socket
      ..add((ByteData(4)..setUint32(0, bytes.length)).buffer.asUint8List())
      ..add(bytes);
  }

  @override
  Future<void> close() async {
    if (_ended) return;
    try {
      await _socket.flush().timeout(const Duration(seconds: 1));
    } on Object {
      // The other end is gone.
    }
    _end();
  }
}
