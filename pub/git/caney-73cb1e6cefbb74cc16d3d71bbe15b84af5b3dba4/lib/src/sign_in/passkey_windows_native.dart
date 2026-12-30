import 'dart:ffi';
import 'dart:isolate';
import 'dart:typed_data';

import 'passkey_windows.dart';

// webauthn.h, version 1 of each structure: the fields below are all the call reads at these versions, so one layout serves every
// Windows that has the DLL. Dart lays the structs out as the C compiler does for the build's own architecture.

final class _ClientData extends Struct {
  @Uint32()
  external int version;
  @Uint32()
  external int cbClientDataJson;
  external Pointer<Uint8> pbClientDataJson;
  external Pointer<Uint16> hashAlgId;
}

final class _Credential extends Struct {
  @Uint32()
  external int version;
  @Uint32()
  external int cbId;
  external Pointer<Uint8> pbId;
  external Pointer<Uint16> credentialType;
}

final class _Options extends Struct {
  @Uint32()
  external int version;
  @Uint32()
  external int timeoutMs;
  @Uint32()
  external int credentialCount;
  external Pointer<_Credential> credentials;
  @Uint32()
  external int extensionCount;
  external Pointer<Void> extensions;
  @Uint32()
  external int authenticatorAttachment;
  @Uint32()
  external int userVerification;
  @Uint32()
  external int flags;
}

final class _Assertion extends Struct {
  @Uint32()
  external int version;
  @Uint32()
  external int cbAuthenticatorData;
  external Pointer<Uint8> pbAuthenticatorData;
  @Uint32()
  external int cbSignature;
  external Pointer<Uint8> pbSignature;
  external _Credential credential;
  @Uint32()
  external int cbUserId;
  external Pointer<Uint8> pbUserId;
}

final _ole32 = DynamicLibrary.open('ole32.dll');
final Pointer<Void> Function(int) _alloc = _ole32
    .lookupFunction<
      Pointer<Void> Function(IntPtr),
      Pointer<Void> Function(int)
    >('CoTaskMemAlloc');
final void Function(Pointer<Void>) _release = _ole32
    .lookupFunction<Void Function(Pointer<Void>), void Function(Pointer<Void>)>(
      'CoTaskMemFree',
    );

/// Memory handed to Windows, freed together.
final class _Block {
  final _pointers = <Pointer<Void>>[];

  Pointer<T> make<T extends NativeType>(int bytes) {
    final pointer = _alloc(bytes);
    if (pointer == nullptr) throw StateError('Out of memory.');
    _pointers.add(pointer);
    return pointer.cast<T>();
  }

  Pointer<Uint8> bytes(Uint8List data) {
    final pointer = make<Uint8>(data.isEmpty ? 1 : data.length);
    pointer.asTypedList(data.length).setAll(0, data);
    return pointer;
  }

  Pointer<Uint16> wide(String text) {
    final units = text.codeUnits;
    final pointer = make<Uint16>((units.length + 1) * 2);
    pointer.asTypedList(units.length + 1)
      ..setAll(0, units)
      ..[units.length] = 0;
    return pointer;
  }

  void free() {
    for (final pointer in _pointers) {
      _release(pointer);
    }
    _pointers.clear();
  }
}

/// The structures `WebAuthNAuthenticatorGetAssertion` takes for [request], in memory the caller frees with [free].
final class EncodedGetRequest {
  EncodedGetRequest._(this._block, this.rpId, this.clientData, this.options);

  factory EncodedGetRequest(WebAuthnGetRequest request) {
    final block = _Block();
    try {
      final clientData = block.make<_ClientData>(sizeOf<_ClientData>());
      clientData.ref
        ..version = 1
        ..cbClientDataJson = request.clientDataJson.length
        ..pbClientDataJson = block.bytes(request.clientDataJson)
        ..hashAlgId = block.wide('SHA-256');
      final count = request.credentialIds.length;
      final credentials = count == 0
          ? nullptr.cast<_Credential>()
          : block.make<_Credential>(count * sizeOf<_Credential>());
      final type = block.wide('public-key');
      for (var i = 0; i < count; i++) {
        final id = request.credentialIds[i];
        credentials[i]
          ..version = 1
          ..cbId = id.length
          ..pbId = block.bytes(id)
          ..credentialType = type;
      }
      final options = block.make<_Options>(sizeOf<_Options>());
      options.ref
        ..version = 1
        ..timeoutMs = request.timeoutMs
        ..credentialCount = count
        ..credentials = credentials
        ..extensionCount = 0
        ..extensions = nullptr
        ..authenticatorAttachment = 0
        ..userVerification = request.userVerification
        ..flags = 0;
      return EncodedGetRequest._(
        block,
        block.wide(request.rpId),
        clientData.cast<Void>(),
        options.cast<Void>(),
      );
    } on Object {
      block.free();
      rethrow;
    }
  }

  final _Block _block;
  final Pointer<Uint16> rpId;

  /// A `WEBAUTHN_CLIENT_DATA` and a `WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS`.
  final Pointer<Void> clientData;
  final Pointer<Void> options;

  void free() => _block.free();
}

Uint8List _copy(Pointer<Uint8> pointer, int length) =>
    length == 0 || pointer == nullptr
    ? Uint8List(0)
    : Uint8List.fromList(pointer.asTypedList(length));

/// A `WEBAUTHN_ASSERTION` read into bytes (copied: Windows owns the memory until `WebAuthNFreeAssertion`).
WebAuthnAssertion readAssertion(Pointer<Void> assertion) {
  final ref = assertion.cast<_Assertion>().ref;
  return WebAuthnAssertion(
    credentialId: _copy(ref.credential.pbId, ref.credential.cbId),
    authenticatorData: _copy(ref.pbAuthenticatorData, ref.cbAuthenticatorData),
    signature: _copy(ref.pbSignature, ref.cbSignature),
    userHandle: ref.cbUserId == 0 ? null : _copy(ref.pbUserId, ref.cbUserId),
  );
}

/// Whether this Windows has webauthn.dll with the calls used here.
bool webAuthnPresent() {
  try {
    final library = DynamicLibrary.open('webauthn.dll');
    library.lookup('WebAuthNAuthenticatorGetAssertion');
    library.lookup('WebAuthNFreeAssertion');
    return true;
  } on Object {
    return false;
  }
}

/// The version number webauthn.dll reports (`WebAuthNGetApiVersionNumber`).
int webAuthnApiVersion() => DynamicLibrary.open('webauthn.dll')
    .lookupFunction<Uint32 Function(), int Function()>(
      'WebAuthNGetApiVersionNumber',
    )();

/// The call into webauthn.dll, on a separate isolate: it returns when the person has answered Windows' dialog, which is as long
/// as they take, and the UI thread must stay free.
Future<WebAuthnAssertion> callWebAuthn(WebAuthnGetRequest request) =>
    Isolate.run(() => _callBlocking(request));

WebAuthnAssertion _callBlocking(WebAuthnGetRequest request) {
  final webauthn = DynamicLibrary.open('webauthn.dll');
  final user32 = DynamicLibrary.open('user32.dll');
  final getAssertion = webauthn
      .lookupFunction<
        Int32 Function(
          IntPtr,
          Pointer<Uint16>,
          Pointer<_ClientData>,
          Pointer<_Options>,
          Pointer<Pointer<Void>>,
        ),
        int Function(
          int,
          Pointer<Uint16>,
          Pointer<_ClientData>,
          Pointer<_Options>,
          Pointer<Pointer<Void>>,
        )
      >('WebAuthNAuthenticatorGetAssertion');
  final freeAssertion = webauthn
      .lookupFunction<
        Void Function(Pointer<Void>),
        void Function(Pointer<Void>)
      >('WebAuthNFreeAssertion');
  final foreground = user32.lookupFunction<IntPtr Function(), int Function()>(
    'GetForegroundWindow',
  )();
  // The dialog needs an owner window; the desktop's stands in when none of this app's is in front.
  final window = foreground != 0
      ? foreground
      : user32.lookupFunction<IntPtr Function(), int Function()>(
          'GetDesktopWindow',
        )();

  final encoded = EncodedGetRequest(request);
  final out = encoded._block.make<Pointer<Void>>(sizeOf<Pointer<Void>>());
  out.value = nullptr;
  try {
    final result = getAssertion(
      window,
      encoded.rpId,
      encoded.clientData.cast(),
      encoded.options.cast(),
      out,
    );
    if (result != 0) throw WebAuthnError(result);
    final assertion = out.value;
    if (assertion == nullptr) throw const WebAuthnError(0x80004003);
    try {
      return readAssertion(assertion);
    } finally {
      freeAssertion(assertion);
    }
  } finally {
    encoded.free();
  }
}
