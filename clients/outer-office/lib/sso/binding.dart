import 'dart:convert';
import 'dart:typed_data';

import 'package:cryptography/cryptography.dart';

/// What binds a ticket to the TLS connection it is sent on: `tls-server-end-point:` and the hash
/// of the server's certificate [der], by the hash of the certificate's own signature, and SHA-256
/// where that is MD5 or SHA-1 (RFC 5929 section 4.1). The gateway computes the same from the
/// certificate its proxy presents.
///
/// Throws a [FormatException] for what is not a certificate, and for one whose signature names no
/// single hash (Ed25519), for which no binding is defined.
Future<Uint8List> tlsServerEndPoint(Uint8List der) async {
  final hash = await _hashOf(der).hash(der);
  return Uint8List.fromList([
    ...ascii.encode('tls-server-end-point:'),
    ...hash.bytes,
  ]);
}

/// [data] as Windows takes it: a `SEC_CHANNEL_BINDINGS`, whose eight 32-bit fields name no address
/// of either side, then the length of the data that follows them and where it begins.
Uint8List channelBindings(Uint8List data) {
  const header = 32;
  final bytes = Uint8List(header + data.length)..setAll(header, data);
  ByteData.sublistView(bytes)
    ..setUint32(24, data.length, Endian.little)
    ..setUint32(28, header, Endian.little);
  return bytes;
}

const _pss = '2a864886f70d01010a';

/// The hash the signature of the certificate [der] is made with.
HashAlgorithm _hashOf(Uint8List der) {
  // Certificate ::= SEQUENCE { tbsCertificate, signatureAlgorithm, signature }
  final certificate = _Der(der).enter(0x30);
  certificate.skip(0x30);
  final algorithm = certificate.enter(0x30);
  var name = algorithm.oid();
  if (name == _pss) {
    // RSASSA-PSS-params ::= SEQUENCE { [0] hashAlgorithm DEFAULT sha1, ... }
    final parameters = algorithm.enter(0x30);
    name = parameters.at(0xa0)
        ? parameters.enter(0xa0).enter(0x30).oid()
        : '2b0e03021a';
  }
  return switch (name) {
    // MD5 and SHA-1 with RSA, SHA-1 with ECDSA, SHA-1 by itself; then SHA-256 with RSA, with
    // ECDSA, and by itself, as the others below.
    '2a864886f70d010104' ||
    '2a864886f70d010105' ||
    '2a8648ce3d0401' ||
    '2b0e03021a' ||
    '2a864886f70d01010b' ||
    '2a8648ce3d040302' ||
    '608648016503040201' => Sha256(),
    '2a864886f70d01010e' ||
    '2a8648ce3d040301' ||
    '608648016503040204' => Sha224(),
    '2a864886f70d01010c' ||
    '2a8648ce3d040303' ||
    '608648016503040202' => Sha384(),
    '2a864886f70d01010d' ||
    '2a8648ce3d040304' ||
    '608648016503040203' => Sha512(),
    _ => throw const FormatException(
      "The certificate's signature names no hash a binding is defined for",
    ),
  };
}

/// Reads DER values one after another.
class _Der {
  _Der(this._bytes);

  final Uint8List _bytes;
  var _next = 0;

  static const _bad = FormatException('This is not a certificate');

  int _byte() => _next < _bytes.length ? _bytes[_next++] : throw _bad;

  /// Whether a value of [tag] comes next.
  bool at(int tag) => _next < _bytes.length && _bytes[_next] == tag;

  Uint8List _value(int tag) {
    if (_byte() != tag) throw _bad;
    var length = _byte();
    if (length > 0x7f) {
      final octets = length & 0x7f;
      if (octets == 0 || octets > 4) throw _bad;
      length = 0;
      for (var i = 0; i < octets; i++) {
        length = length * 256 + _byte();
      }
    }
    if (length > _bytes.length - _next) throw _bad;
    final value = Uint8List.sublistView(_bytes, _next, _next + length);
    _next += length;
    return value;
  }

  void skip(int tag) => _value(tag);

  _Der enter(int tag) => _Der(_value(tag));

  /// The next object identifier, its encoding in hex.
  String oid() =>
      [for (final byte in _value(0x06)) byte.toRadixString(16).padLeft(2, '0')]
          .join();
}
