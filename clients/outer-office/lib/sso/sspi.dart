import 'dart:ffi';
import 'dart:isolate';
import 'dart:typed_data';

import 'binding.dart';
import 'negotiator.dart';

/// The person's side of one Kerberos exchange. [close] it, whatever became of it.
abstract interface class TicketLogin {
  /// The token to send: the first, or the answer to the server's [token]; null when there is
  /// nothing more to send. Throws [NegotiateFailure.noTicket] when the system has none.
  Future<Uint8List?> next(Uint8List? token);

  /// Whether the server's last [token] proves that it is the service the ticket was for.
  Future<bool> proves(Uint8List token);

  void close();
}

// sspi.h. Dart lays the structs out as the C compiler does for the build's own architecture.

final class _Handle extends Struct {
  @UintPtr()
  external int lower;
  @UintPtr()
  external int upper;
}

/// What one login holds, in memory every isolate reaches by its address.
final class _Held extends Struct {
  external _Handle credential;
  external _Handle context;
  @Int32()
  external int hasContext;
}

final class _Buffer extends Struct {
  @Uint32()
  external int size;
  @Uint32()
  external int type;
  external Pointer<Uint8> data;
}

final class _Buffers extends Struct {
  @Uint32()
  external int version;
  @Uint32()
  external int count;
  external Pointer<_Buffer> buffers;
}

const _outbound = 2; // SECPKG_CRED_OUTBOUND
const _tokenBuffer = 2; // SECBUFFER_TOKEN
const _bindingsBuffer = 14; // SECBUFFER_CHANNEL_BINDINGS
const _mutual = 0x2; // ISC_REQ_MUTUAL_AUTH, and ISC_RET_MUTUAL_AUTH
const _allocate = 0x100; // ISC_REQ_ALLOCATE_MEMORY
const _connection = 0x800; // ISC_REQ_CONNECTION
const _native = 0x10; // SECURITY_NATIVE_DREP
const _done = 0; // SEC_E_OK
const _continue = 0x00090312; // SEC_I_CONTINUE_NEEDED

final _secur32 = DynamicLibrary.open('secur32.dll');
final _ole32 = DynamicLibrary.open('ole32.dll');

final _acquire = _secur32
    .lookupFunction<
      Int32 Function(
        Pointer<Uint16>,
        Pointer<Uint16>,
        Uint32,
        Pointer<Void>,
        Pointer<Void>,
        Pointer<Void>,
        Pointer<Void>,
        Pointer<_Handle>,
        Pointer<Int64>,
      ),
      int Function(
        Pointer<Uint16>,
        Pointer<Uint16>,
        int,
        Pointer<Void>,
        Pointer<Void>,
        Pointer<Void>,
        Pointer<Void>,
        Pointer<_Handle>,
        Pointer<Int64>,
      )
    >('AcquireCredentialsHandleW');

final _initialize = _secur32
    .lookupFunction<
      Int32 Function(
        Pointer<_Handle>,
        Pointer<_Handle>,
        Pointer<Uint16>,
        Uint32,
        Uint32,
        Uint32,
        Pointer<_Buffers>,
        Uint32,
        Pointer<_Handle>,
        Pointer<_Buffers>,
        Pointer<Uint32>,
        Pointer<Int64>,
      ),
      int Function(
        Pointer<_Handle>,
        Pointer<_Handle>,
        Pointer<Uint16>,
        int,
        int,
        int,
        Pointer<_Buffers>,
        int,
        Pointer<_Handle>,
        Pointer<_Buffers>,
        Pointer<Uint32>,
        Pointer<Int64>,
      )
    >('InitializeSecurityContextW');

final _deleteContext = _secur32
    .lookupFunction<
      Int32 Function(Pointer<_Handle>),
      int Function(Pointer<_Handle>)
    >('DeleteSecurityContext');
final _freeCredential = _secur32
    .lookupFunction<
      Int32 Function(Pointer<_Handle>),
      int Function(Pointer<_Handle>)
    >('FreeCredentialsHandle');
final _freeBuffer = _secur32
    .lookupFunction<
      Int32 Function(Pointer<Uint8>),
      int Function(Pointer<Uint8>)
    >('FreeContextBuffer');

final _alloc = _ole32
    .lookupFunction<
      Pointer<Void> Function(IntPtr),
      Pointer<Void> Function(int)
    >('CoTaskMemAlloc');
final _release = _ole32
    .lookupFunction<Void Function(Pointer<Void>), void Function(Pointer<Void>)>(
      'CoTaskMemFree',
    );

/// Memory lent to Windows for one call, freed together.
final class _Lent {
  final _pointers = <Pointer<Void>>[];

  /// [size] bytes, all zero.
  Pointer<T> zeroed<T extends NativeType>(int size) {
    final pointer = _alloc(size);
    if (pointer == nullptr) throw StateError('Out of memory.');
    _pointers.add(pointer);
    pointer.cast<Uint8>().asTypedList(size).fillRange(0, size, 0);
    return pointer.cast<T>();
  }

  Pointer<Uint8> bytes(Uint8List data) =>
      zeroed<Uint8>(data.length + 1)..asTypedList(data.length).setAll(0, data);

  Pointer<Uint16> wide(String text) =>
      zeroed<Uint16>((text.length + 1) * 2)
        ..asTypedList(text.length).setAll(0, text.codeUnits);

  void free() {
    _pointers.forEach(_release);
    _pointers.clear();
  }
}

/// Windows' own, for the person's logon session: SSPI's `Negotiate` package, asked to prove the
/// server too. Each step runs beside the app's isolate, since Windows may ask the domain first.
final class SspiLogin implements TicketLogin {
  SspiLogin._(this._held, this._service, this._bindings);

  /// A login to [service] (`HTTP/NAME`), its ticket bound to the connection [binding] names. It
  /// asks nobody anything yet.
  static SspiLogin open(String service, Uint8List binding) {
    final lent = _Lent();
    final held = _alloc(sizeOf<_Held>()).cast<_Held>();
    if (held == nullptr) throw StateError('Out of memory.');
    var kept = false;
    try {
      held.ref.hasContext = 0;
      final status = _acquire(
        nullptr,
        lent.wide('Negotiate'),
        _outbound,
        nullptr,
        nullptr,
        nullptr,
        nullptr,
        _credentialOf(held),
        lent.zeroed<Int64>(8),
      );
      if (status != _done) throw NegotiateFailure.noTicket;
      kept = true;
      return SspiLogin._(held.address, service, channelBindings(binding));
    } finally {
      lent.free();
      if (!kept) _release(held.cast());
    }
  }

  /// The address of the [_Held]; 0 once closed.
  int _held;
  final String _service;
  final Uint8List _bindings;

  static Pointer<_Handle> _credentialOf(Pointer<_Held> held) => held.cast();

  static Pointer<_Handle> _contextOf(Pointer<_Held> held) =>
      Pointer.fromAddress(held.address + sizeOf<_Handle>());

  Future<_Step> _step(Uint8List? token) {
    if (_held == 0) throw StateError('This login is closed.');
    final (held, service, bindings) = (_held, _service, _bindings);
    return Isolate.run(
      () => _initializeContext(held, service, bindings, token),
    );
  }

  @override
  Future<Uint8List?> next(Uint8List? token) async {
    final step = await _step(token);
    if (step.status != _done && step.status != _continue) {
      throw NegotiateFailure.noTicket;
    }
    return step.token;
  }

  @override
  Future<bool> proves(Uint8List token) async {
    final step = await _step(token);
    return step.status == _done && step.attributes & _mutual != 0;
  }

  /// Frees both handles; whether Windows knew each of them.
  @override
  bool close() {
    if (_held == 0) return true;
    final held = Pointer<_Held>.fromAddress(_held);
    _held = 0;
    final context = held.ref.hasContext == 0
        ? _done
        : _deleteContext(_contextOf(held));
    final credential = _freeCredential(_credentialOf(held));
    _release(held.cast());
    return context == _done && credential == _done;
  }
}

typedef _Step = ({int status, int attributes, Uint8List? token});

/// One `InitializeSecurityContextW`, with everything it is lent or gives freed again but the
/// context, which stays in the [_Held] at [address].
_Step _initializeContext(
  int address,
  String service,
  Uint8List bindings,
  Uint8List? token,
) {
  final held = Pointer<_Held>.fromAddress(address);
  final context = SspiLogin._contextOf(held);
  final lent = _Lent();
  Pointer<_Buffer>? given;
  try {
    final taken = lent.zeroed<_Buffer>(sizeOf<_Buffer>() * 2);
    taken[0]
      ..size = bindings.length
      ..type = _bindingsBuffer
      ..data = lent.bytes(bindings);
    if (token != null) {
      taken[1]
        ..size = token.length
        ..type = _tokenBuffer
        ..data = lent.bytes(token);
    }
    final input = lent.zeroed<_Buffers>(sizeOf<_Buffers>());
    input.ref
      ..count = token == null ? 1 : 2
      ..buffers = taken;
    given = lent.zeroed<_Buffer>(sizeOf<_Buffer>());
    given.ref.type = _tokenBuffer;
    final output = lent.zeroed<_Buffers>(sizeOf<_Buffers>());
    output.ref
      ..count = 1
      ..buffers = given;
    final attributes = lent.zeroed<Uint32>(4);
    final status = _initialize(
      SspiLogin._credentialOf(held),
      held.ref.hasContext == 0 ? nullptr : context,
      lent.wide(service),
      _mutual | _allocate | _connection,
      0,
      _native,
      input,
      0,
      context,
      output,
      attributes,
      lent.zeroed<Int64>(8),
    );
    // A first call that failed made no context; a later one leaves the one there was.
    if (status >= 0) held.ref.hasContext = 1;
    final size = given.ref.size;
    return (
      status: status,
      attributes: attributes.value,
      token: given.ref.data == nullptr || size == 0
          ? null
          : Uint8List.fromList(given.ref.data.asTypedList(size)),
    );
  } finally {
    if (given != null && given.ref.data != nullptr) {
      _freeBuffer(given.ref.data);
    }
    lent.free();
  }
}
