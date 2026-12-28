import 'dart:async';
import 'dart:collection';
import 'dart:ffi';
import 'dart:isolate';
import 'dart:typed_data';

import 'package:cabuya/cabuya.dart';

import '../link/channel.dart';
import '../win32_memory.dart';
import 'place.dart';
import 'unix_place.dart' show placeLimits, placeMessage;

// A named pipe whose first instance is the place: Windows gives it to one process, and takes it back as that ends. The pipe is read and written
// on an isolate of its own, with calls that do not hold (overlapped).

typedef _Handle = Pointer<Void>;

final _kernel32 = DynamicLibrary.open('kernel32.dll');
final _advapi32 = DynamicLibrary.open('advapi32.dll');
final _user32 = DynamicLibrary.open('user32.dll');
final _ntdll = DynamicLibrary.open('ntdll.dll');

final _allocate = _kernel32
    .lookupFunction<
      _Handle Function(Uint32, UintPtr),
      _Handle Function(int, int)
    >('GlobalAlloc');
final _free = _kernel32
    .lookupFunction<_Handle Function(_Handle), _Handle Function(_Handle)>(
      'GlobalFree',
    );
final _localFree = _kernel32
    .lookupFunction<_Handle Function(_Handle), _Handle Function(_Handle)>(
      'LocalFree',
    );
final _lastError = _kernel32.lookupFunction<Uint32 Function(), int Function()>(
  'GetLastError',
);
final _createPipe = _kernel32
    .lookupFunction<
      _Handle Function(
        Pointer<Uint16>,
        Uint32,
        Uint32,
        Uint32,
        Uint32,
        Uint32,
        Uint32,
        _Handle,
      ),
      _Handle Function(Pointer<Uint16>, int, int, int, int, int, int, _Handle)
    >('CreateNamedPipeW');
final _openPipe = _kernel32
    .lookupFunction<
      _Handle Function(
        Pointer<Uint16>,
        Uint32,
        Uint32,
        _Handle,
        Uint32,
        Uint32,
        _Handle,
      ),
      _Handle Function(Pointer<Uint16>, int, int, _Handle, int, int, _Handle)
    >('CreateFileW');
final _pipeState = _kernel32
    .lookupFunction<
      Int32 Function(_Handle, Pointer<Uint32>, _Handle, _Handle),
      int Function(_Handle, Pointer<Uint32>, _Handle, _Handle)
    >('SetNamedPipeHandleState');
// Those of ntdll answer with what became of the call. The others leave that to GetLastError, which Dart's runtime may have overwritten by the
// time it is asked.
typedef _TransferNative = Int32 Function(
  _Handle,
  _Handle,
  _Handle,
  _Handle,
  _Handle,
  _Handle,
  Uint32,
  _Handle,
  _Handle,
);
typedef _Transfer = int Function(
  _Handle,
  _Handle,
  _Handle,
  _Handle,
  _Handle,
  _Handle,
  int,
  _Handle,
  _Handle,
);
final _read = _ntdll.lookupFunction<_TransferNative, _Transfer>('NtReadFile');
final _write = _ntdll.lookupFunction<_TransferNative, _Transfer>('NtWriteFile');
final _control = _ntdll
    .lookupFunction<
      Int32 Function(
        _Handle,
        _Handle,
        _Handle,
        _Handle,
        _Handle,
        Uint32,
        _Handle,
        Uint32,
        _Handle,
        Uint32,
      ),
      int Function(
        _Handle,
        _Handle,
        _Handle,
        _Handle,
        _Handle,
        int,
        _Handle,
        int,
        _Handle,
        int,
      )
    >('NtFsControlFile');
final _waitOne = _kernel32
    .lookupFunction<
      Uint32 Function(_Handle, Uint32),
      int Function(_Handle, int)
    >('WaitForSingleObject');
final _cancel = _kernel32
    .lookupFunction<
      Int32 Function(_Handle, _Handle),
      int Function(_Handle, _Handle)
    >('CancelIoEx');
final _createEvent = _kernel32
    .lookupFunction<
      _Handle Function(_Handle, Int32, Int32, _Handle),
      _Handle Function(_Handle, int, int, _Handle)
    >('CreateEventW');
final _setEvent = _kernel32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>('SetEvent');
final _waitAny = _kernel32
    .lookupFunction<
      Uint32 Function(Uint32, Pointer<_Handle>, Int32, Uint32),
      int Function(int, Pointer<_Handle>, int, int)
    >('WaitForMultipleObjects');
final _close = _kernel32
    .lookupFunction<Int32 Function(_Handle), int Function(_Handle)>(
      'CloseHandle',
    );
// It returns a BOOL where a finalizer returns nothing: the value is left in a register and never read.
final _closeAtEnd = NativeFinalizer(
  _kernel32.lookup<NativeFinalizerFunction>('CloseHandle'),
);
typedef _PipeProcessNative = Int32 Function(_Handle, Pointer<Uint32>);
typedef _PipeProcess = int Function(_Handle, Pointer<Uint32>);
final _serverOf = _kernel32.lookupFunction<_PipeProcessNative, _PipeProcess>(
  'GetNamedPipeServerProcessId',
);
final _thisProcess = _kernel32
    .lookupFunction<Uint32 Function(), int Function()>('GetCurrentProcessId');
final _sessionOf = _kernel32
    .lookupFunction<
      Int32 Function(Uint32, Pointer<Uint32>),
      int Function(int, Pointer<Uint32>)
    >('ProcessIdToSessionId');
final _openProcess = _kernel32
    .lookupFunction<
      _Handle Function(Uint32, Int32, Uint32),
      _Handle Function(int, int, int)
    >('OpenProcess');
final _timesOf = _kernel32
    .lookupFunction<
      Int32 Function(_Handle, _Handle, _Handle, _Handle, _Handle),
      int Function(_Handle, _Handle, _Handle, _Handle, _Handle)
    >('GetProcessTimes');
final _openToken = _advapi32
    .lookupFunction<
      Int32 Function(_Handle, Uint32, Pointer<_Handle>),
      int Function(_Handle, int, Pointer<_Handle>)
    >('OpenProcessToken');
final _tokenInformation = _advapi32
    .lookupFunction<
      Int32 Function(_Handle, Int32, _Handle, Uint32, Pointer<Uint32>),
      int Function(_Handle, int, _Handle, int, Pointer<Uint32>)
    >('GetTokenInformation');
final _sidText = _advapi32
    .lookupFunction<
      Int32 Function(_Handle, Pointer<Pointer<Uint16>>),
      int Function(_Handle, Pointer<Pointer<Uint16>>)
    >('ConvertSidToStringSidW');
final _securityOf = _advapi32
    .lookupFunction<
      Uint32 Function(
        _Handle,
        Int32,
        Uint32,
        Pointer<_Handle>,
        _Handle,
        _Handle,
        Pointer<_Handle>,
        Pointer<_Handle>,
      ),
      int Function(
        _Handle,
        int,
        int,
        Pointer<_Handle>,
        _Handle,
        _Handle,
        Pointer<_Handle>,
        Pointer<_Handle>,
      )
    >('GetSecurityInfo');
final _descriptor = _advapi32
    .lookupFunction<
      Int32 Function(Pointer<Uint16>, Uint32, Pointer<_Handle>, _Handle),
      int Function(Pointer<Uint16>, int, Pointer<_Handle>, _Handle)
    >('ConvertStringSecurityDescriptorToSecurityDescriptorW');
final _allowForeground = _user32
    .lookupFunction<Int32 Function(Uint32), int Function(int)>(
      'AllowSetForegroundWindow',
    );

const _denied = 5, _allBusy = 231;

/// What a failed call is told with where GetLastError reads 0 after it: no code of Windows', to be asked again.
const _unsaid = 1 << 32;
final _connected = 0xC00000B2.toSigned(32);
const _overlapped = 0x40000000, _firstInstance = 0x80000;
// As many as one wait has room for: two events each, and one to be woken.
const _instances = 31;
const _invalid = -1;

_Handle _at(_Handle memory, int bytes) =>
    Pointer.fromAddress(memory.address + bytes);

String _sidOf(_Handle sid) => withFixed(8, (memory) {
  final text = memory.cast<Pointer<Uint16>>();
  if (_sidText(sid, text) == 0) return '';
  final units = text.value;
  var end = 0;
  while (units[end] != 0) {
    end++;
  }
  final words = String.fromCharCodes(units.asTypedList(end));
  _localFree(units.cast());
  return words;
});

/// Whose this process is and with what rights (its integrity level), as the texts of two SIDs; null when Windows does not say.
typedef Self = ({String person, String level});

Self? thisSelf() => withFixed(512, (memory) {
  final out = memory.cast<_Handle>();
  // The process's own pseudo handle, and TOKEN_QUERY.
  if (_openToken(Pointer.fromAddress(-1), 8, out) == 0) return null;
  final token = out.value;
  String ask(int what) {
    final answer = _at(memory, 16);
    return _tokenInformation(token, what, answer, 496, memory.cast()) == 0
        ? ''
        : _sidOf(answer.cast<_Handle>().value);
  }

  try {
    // TokenUser and TokenIntegrityLevel.
    final self = (person: ask(1), level: ask(25));
    return self.person.isEmpty || self.level.isEmpty ? null : self;
  } finally {
    _close(token);
  }
});

int _rank(String level) => int.tryParse(level.split('-').last) ?? 0;

/// Whether [pipe] was made by a process of the same person with no fewer rights than this one's. Windows gives an object no owner but its maker,
/// and no level above its maker's; the number of the process says less, since it may be another's by now. Null where the pipe has just gone.
bool? _isOurs(_Handle pipe, Self self) => withFixed(24, (memory) {
  final out = memory.cast<_Handle>();
  // SE_KERNEL_OBJECT, OWNER_SECURITY_INFORMATION and LABEL_SECURITY_INFORMATION.
  if (_securityOf(pipe, 6, 0x11, out, nullptr, nullptr, out + 1, out + 2) !=
      0) {
    return null;
  }
  try {
    final owner = out.value, labels = out[1];
    if (owner == nullptr || labels == nullptr) return false;
    if (_sidOf(owner) != self.person) return false;
    // An ACL: its count of entries, and each with its type, its size and, after 8 bytes, its SID.
    final count = _at(labels, 4).cast<Uint16>().value;
    for (var i = 0, at = 8; i < count; i++) {
      final entry = _at(labels, at);
      // SYSTEM_MANDATORY_LABEL_ACE_TYPE.
      if (entry.cast<Uint8>().value == 0x11) {
        return _rank(_sidOf(_at(entry, 8))) >= _rank(self.level);
      }
      at += _at(entry, 2).cast<Uint16>().value;
    }
    return false;
  } finally {
    _localFree(out[2]);
  }
});

int _session() => withFixed(4, (memory) {
  final session = memory.cast<Uint32>();
  _sessionOf(_thisProcess(), session);
  return session.value;
});

int _serverProcess(_Handle pipe) => withFixed(
  4,
  (memory) =>
      _serverOf(pipe, memory.cast()) == 0 ? 0 : memory.cast<Uint32>().value,
);

/// When the process began.
DateTime? _begun(int id) {
  // PROCESS_QUERY_LIMITED_INFORMATION.
  final process = _openProcess(0x1000, 0, id);
  if (process == nullptr) return null;
  final since = withFixed(32, (memory) {
    final done = _timesOf(
      process,
      memory,
      _at(memory, 8),
      _at(memory, 16),
      _at(memory, 24),
    );
    return done == 0 ? 0 : memory.cast<Uint64>().value;
  });
  _close(process);
  // Tenths of a microsecond since 1601.
  return since == 0
      ? null
      : DateTime.fromMicrosecondsSinceEpoch(since ~/ 10 - 11644473600000000);
}

/// Who may open the pipe: this person alone, and no process with fewer rights than this one. Without it everybody may read a pipe. The owner is
/// named, since an administrator's objects may be given to the administrators.
String _rights(Self self) =>
    'O:${self.person}D:P(A;;GA;;;${self.person})S:(ML;;NWNR;;;${self.level})';

/// Why the call before failed, negative.
int _failure(int Function()? lastError) {
  final code = (lastError ?? _lastError)();
  return -(code == 0 ? _unsaid : code);
}

/// An instance of the pipe [name] with [rights], as an address; the error, negative, when Windows makes none.
int _makePipe(
  String name,
  String rights, {
  required bool first,
  int Function()? lastError,
}) => withText(
  rights,
  (words) => withFixed(32, (memory) {
    final descriptor = memory.cast<_Handle>();
    // SDDL_REVISION_1.
    if (_descriptor(words, 1, descriptor, nullptr) == 0) {
      return _failure(lastError);
    }
    // SECURITY_ATTRIBUTES.
    final attributes = _at(memory, 8);
    attributes.cast<Uint32>().value = 24;
    _at(attributes, 8).cast<_Handle>().value = descriptor.value;
    try {
      return withText(name, (name) {
        final pipe = _createPipe(
          name,
          // PIPE_ACCESS_DUPLEX; whole messages, and nobody from another computer (PIPE_REJECT_REMOTE_CLIENTS).
          3 | _overlapped | (first ? _firstInstance : 0),
          4 | 2 | 8,
          _instances,
          placeMessage,
          placeMessage,
          0,
          attributes,
        );
        // Before the memory is freed, which sets it too.
        return pipe.address == _invalid ? _failure(lastError) : pipe.address;
      });
    } finally {
      _localFree(descriptor.value);
    }
  }),
);

final class Win32Place implements AppPlace {
  Win32Place(this._name, [this._self, this._error]);

  final String _name;

  /// Who this start is, where a test says it.
  final Self? _self;

  /// `GetLastError`, where a test answers for it.
  final int Function()? _error;

  @override
  Future<Attempt> attempt() async {
    // Compiled and resolved before the calls it is asked about.
    _lastError();
    final self = _self ?? thisSelf();
    if (self == null) return const PlaceMissing('No person of the process.');
    final name = '\\\\.\\pipe\\caney-${self.person}-${_session()}-$_name';
    final rights = _rights(self);
    final made = _makePipe(name, rights, first: true, lastError: _error);
    if (made > 0) {
      final pipes = await _Pipes.start(made, serve: (name, rights));
      return pipes == null
          ? const PlaceMissing('No thread for the pipe.')
          : PlaceTaken(pipes.arrived.stream, pipes.end);
    }
    final opened = withText(name, (name) {
      // GENERIC_READ and GENERIC_WRITE, OPEN_EXISTING. The other end may learn who this is and not act as them (SECURITY_IDENTIFICATION).
      final pipe = _openPipe(
        name,
        0xC0000000,
        0,
        nullptr,
        3,
        _overlapped | 0x110000,
        nullptr,
      );
      return pipe.address == _invalid ? _failure(_error) : pipe.address;
    });
    if (opened == -_denied) return const PlaceDenied();
    if (opened < 0) {
      // Every instance has somebody, or the one that had the name has just gone.
      const again = {-_allBusy, -_unsaid};
      return again.contains(opened) || again.contains(made) || made == -_denied
          ? const PlaceBusy()
          : PlaceMissing('Windows made no pipe: error ${-made}.');
    }
    final pipe = Pointer<Void>.fromAddress(opened);
    final ours = _isOurs(pipe, self);
    if (ours != true) {
      _close(pipe);
      return ours == null ? const PlaceBusy() : const PlaceDenied();
    }
    // The person started this one: it may give the right to come to the front away.
    final process = _serverProcess(pipe);
    _allowForeground(process);
    withFixed(4, (memory) {
      // PIPE_READMODE_MESSAGE.
      memory.cast<Uint32>().value = 2;
      _pipeState(pipe, memory.cast(), nullptr, nullptr);
    });
    final pipes = await _Pipes.start(pipe.address);
    if (pipes == null) return const PlaceMissing('No thread for the pipe.');
    return PlaceHeld(await pipes.arrived.stream.first, since: _begun(process));
  }
}

typedef _Serve = (String name, String rights);
typedef _Given = ({SendPort answers, int wake, int pipe, _Serve? serve});

/// The isolate with the pipes, as the app sees it.
final class _Pipes {
  _Pipes._(this._wake);

  static Future<_Pipes?> start(int pipe, {_Serve? serve}) async {
    final wake = _createEvent(nullptr, 0, 0, nullptr);
    final pipes = _Pipes._(wake);
    final answers = ReceivePort('caney one app');
    final ready = Completer<bool>();
    answers.listen((message) {
      switch (message) {
        case final SendPort orders:
          pipes._orders = orders;
          ready.complete(true);
        case (final int id, final Uint8List bytes):
          pipes._open[id]?._incoming.add(bytes);
        case (final int id, true):
          pipes.arrived.add(pipes._open[id] = _PipeChannel(pipes, id));
        case (final int id, false):
          pipes._gone(id);
        // The isolate ended.
        case null:
          answers.close();
          pipes._orders = null;
          pipes._open.keys.toList().forEach(pipes._gone);
          _close(wake);
          if (!ready.isCompleted) ready.complete(false);
          pipes._ended.complete();
      }
    });
    try {
      await Isolate.spawn(
        _work,
        (
          answers: answers.sendPort,
          wake: wake.address,
          pipe: pipe,
          serve: serve,
        ),
        onExit: answers.sendPort,
        debugName: 'caney one app',
      );
    } on Object {
      answers.close();
      _close(Pointer.fromAddress(pipe));
      _close(wake);
      return null;
    }
    return await ready.future ? pipes : null;
  }

  final _Handle _wake;
  SendPort? _orders;
  final _open = <int, _PipeChannel>{};
  final arrived = StreamController<LinkChannel>();
  final _ended = Completer<void>();

  bool _order(int id, Uint8List? bytes) {
    final orders = _orders;
    if (orders == null) return false;
    orders.send((id, bytes));
    _setEvent(_wake);
    return true;
  }

  void _gone(int id) => unawaited(_open.remove(id)?._incoming.close());

  Future<void> end() {
    _order(_all, null);
    return _ended.future;
  }
}

const _all = -1;

final class _PipeChannel implements LinkChannel, ChannelTerms {
  _PipeChannel(this._pipes, this._id);

  final _Pipes _pipes;
  final int _id;
  final _incoming = StreamController<Uint8List>();

  @override
  MuxLimits get limits => placeLimits;

  @override
  void begin({required bool first}) {}

  @override
  Stream<Uint8List> get incoming => _incoming.stream;

  @override
  Future<void> send(Uint8List bytes) async {
    if (!_pipes._open.containsKey(_id) || !_pipes._order(_id, bytes)) {
      throw const StreamEnded('link-lost');
    }
  }

  @override
  Future<void> close() async {
    if (_pipes._open.containsKey(_id)) _pipes._order(_id, null);
  }
}

/// A call under way: its IO_STATUS_BLOCK and event, and the memory it reads or writes.
final class _Call {
  _Call(int bytes) : memory = _allocate(0x40, bytes);

  final _Handle status = _allocate(0x40, 16);
  final _Handle memory;
  final _Handle event = _createEvent(nullptr, 1, 0, nullptr);
  bool under = false;

  /// Whether a call that answered [answer] was made: it is over as [event] is set, or was at once.
  bool made(int answer) => under = answer >= 0;

  bool get over => _waitOne(event, 0) == 0;

  /// Whether it did what it was for, all of it.
  bool get succeeded => status.cast<Int32>().value == 0;
  int get bytes => _at(status, 8).cast<Uint32>().value;

  /// Ends it if it is under way, so that Windows writes no more into its memory.
  void end(_Handle pipe) {
    if (under) {
      _cancel(pipe, status);
      // Never seen to be needed for as long; its memory is given up then.
      if (_waitOne(event, 2000) != 0) return;
    }
    _close(event);
    _free(status);
    _free(memory);
  }
}

final class _Pipe implements Finalizable {
  _Pipe(this.id, this.handle) {
    _closeAtEnd.attach(this, handle, detach: this);
  }

  final int id;
  final _Handle handle;
  final read = _Call(placeMessage), write = _Call(placeMessage);
  final toWrite = Queue<Uint8List>();
  bool connected = false, closing = false, over = false;
}

Future<void> _work(_Given given) async {
  final orders = ReceivePort();
  final pipes = <int, _Pipe>{};
  final events = _allocate(0x40, 8 * 64).cast<_Handle>();
  final serve = given.serve;
  var last = 0;
  final ending = Stopwatch();

  void tell(int id, Object what) => given.answers.send((id, what));

  void listen(_Pipe pipe) {
    // FSCTL_PIPE_LISTEN.
    final answer = _control(
      pipe.handle,
      pipe.read.event,
      nullptr,
      nullptr,
      pipe.read.status,
      0x110008,
      nullptr,
      0,
      nullptr,
      0,
    );
    if (answer == _connected) {
      // It came before it was waited for: no event will say so.
      pipe.connected = true;
    } else if (!pipe.read.made(answer)) {
      pipe.over = true;
    }
  }

  void transfer(_Pipe pipe, _Call call, _Transfer how, int bytes) {
    if (!call.made(
      how(
        pipe.handle,
        call.event,
        nullptr,
        nullptr,
        call.status,
        call.memory,
        bytes,
        nullptr,
        nullptr,
      ),
    )) {
      pipe.over = true;
    }
  }

  void readOn(_Pipe pipe) => transfer(pipe, pipe.read, _read, placeMessage);

  void writeOn(_Pipe pipe) {
    if (pipe.over || pipe.write.under || pipe.toWrite.isEmpty) return;
    final bytes = pipe.toWrite.removeFirst();
    pipe.write.memory.cast<Uint8>().asTypedList(bytes.length).setAll(0, bytes);
    transfer(pipe, pipe.write, _write, bytes.length);
  }

  void welcome(_Pipe pipe) {
    pipe.connected = true;
    tell(pipe.id, true);
    readOn(pipe);
  }

  // One instance always waits for the next start, for as long as there is room for one.
  void wait() {
    if (serve == null ||
        ending.isRunning ||
        pipes.length >= _instances ||
        pipes.values.any((pipe) => !pipe.connected && !pipe.over)) {
      return;
    }
    final made = _makePipe(serve.$1, serve.$2, first: false);
    if (made <= 0) return;
    final pipe = pipes[++last] = _Pipe(last, Pointer.fromAddress(made));
    listen(pipe);
    if (pipe.connected) welcome(pipe);
  }

  void step(_Pipe pipe) {
    final _Pipe(:read, :write) = pipe;
    if (read.under && read.over) {
      read.under = false;
      if (!read.succeeded) {
        // The other end went, or its message is larger than any of a link's.
        pipe.over = true;
      } else if (!pipe.connected) {
        welcome(pipe);
      } else {
        tell(
          pipe.id,
          Uint8List.fromList(read.memory.cast<Uint8>().asTypedList(read.bytes)),
        );
        readOn(pipe);
      }
    }
    if (write.under && write.over) {
      write.under = false;
      if (!write.succeeded) pipe.over = true;
    }
    writeOn(pipe);
    if (pipe.closing && !pipe.write.under && pipe.toWrite.isEmpty) {
      pipe.over = true;
    }
  }

  void finish(_Pipe pipe) {
    pipe.read.end(pipe.handle);
    pipe.write.end(pipe.handle);
    _closeAtEnd.detach(pipe);
    // What was written stays there for the other end to read.
    _close(pipe.handle);
    pipes.remove(pipe.id);
    if (pipe.connected) tell(pipe.id, false);
  }

  orders.listen((order) {
    switch (order) {
      case (_all, _):
        // What is still to be written is, where the other end reads it.
        ending.start();
        for (final pipe in pipes.values) {
          pipe.closing = true;
        }
      case (final int id, final Uint8List bytes):
        if (bytes.length <= placeMessage) pipes[id]?.toWrite.add(bytes);
      case (final int id, null):
        pipes[id]?.closing = true;
    }
  });
  given.answers.send(orders.sendPort);

  final first = pipes[last] = _Pipe(last, Pointer.fromAddress(given.pipe));
  if (serve == null) {
    welcome(first);
  } else {
    listen(first);
    if (first.connected) welcome(first);
  }
  while ((serve != null && !ending.isRunning || pipes.isNotEmpty) &&
      ending.elapsedMilliseconds < 500) {
    var waiting = 0;
    events[waiting++] = Pointer.fromAddress(given.wake);
    for (final pipe in pipes.values) {
      if (pipe.read.under) events[waiting++] = pipe.read.event;
      if (pipe.write.under) events[waiting++] = pipe.write.event;
    }
    if (pipes.values.every((pipe) => !pipe.over)) {
      // In slices: an isolate that is told to end does so only between two calls.
      _waitAny(waiting, events, 0, 200);
    }
    // What the app ordered meanwhile.
    await Future<void>(() {});
    pipes.values.toList().forEach(step);
    wait();
    for (final pipe in pipes.values.where((pipe) => pipe.over).toList()) {
      // The name is free with the last instance: that one goes once there is another, even where a start came and went at the same moment.
      if (pipes.length > 1 || serve == null || ending.isRunning) finish(pipe);
    }
    wait();
  }
  pipes.values.toList().forEach(finish);
  orders.close();
  _free(events.cast());
}
