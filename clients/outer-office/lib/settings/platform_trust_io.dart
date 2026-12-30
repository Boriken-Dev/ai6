import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// `MainActivity`'s channel to Android's trust store.
const trustChannel = MethodChannel('outer_office/trust');

/// Gives every connection the certificates Android trusts, the authorities a person added in its
/// settings included: Dart reads only the system's own. One that cannot be read is left out.
/// [add] takes each as PEM; a test replaces it.
Future<void> trustPlatformCertificates({
  void Function(List<int> pem)? add,
}) async {
  final take =
      add ?? SecurityContext.defaultContext.setTrustedCertificatesBytes;
  final List<Object?> certificates;
  try {
    certificates =
        await trustChannel.invokeListMethod<Object?>('certificates') ??
        const [];
  } on Object catch (error) {
    debugPrint('Outer Office: the trust store: ${error.runtimeType}');
    return;
  }
  var skipped = 0;
  for (final der in certificates) {
    try {
      take(_pem(der! as Uint8List));
    } on TlsException catch (error) {
      if (!'$error'.contains('CERT_ALREADY_IN_HASH_TABLE')) skipped++;
    } on Object {
      skipped++;
    }
  }
  if (skipped > 0) {
    debugPrint(
      'Outer Office: $skipped certificates of the trust store could not be read',
    );
  }
}

List<int> _pem(Uint8List der) {
  final text = base64Encode(der);
  final lines = [
    for (var at = 0; at < text.length; at += 64)
      text.substring(at, at + 64 < text.length ? at + 64 : text.length),
  ];
  return '-----BEGIN CERTIFICATE-----\n${lines.join('\n')}\n-----END CERTIFICATE-----\n'
      .codeUnits;
}

/// Who issued the certificate [origin] shows, when this device refuses it. The connection is
/// refused all the same and nothing is sent over it.
Future<String?> refusedIssuer(Uri origin) async {
  String? issuer;
  try {
    final socket = await SecureSocket.connect(
      origin.host,
      origin.port,
      timeout: const Duration(seconds: 10),
      onBadCertificate: (certificate) {
        issuer = certificate.issuer;
        return false;
      },
    );
    socket.destroy();
  } on Object {
    // The refusal that was asked for.
  }
  return issuer;
}
