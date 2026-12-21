import 'dart:typed_data';

import 'package:coqui_acp/secret.dart';

class DeviceSigner {
  DeviceSigner(this.spki, this.sign);
  final Uint8List spki;
  final AcpSecretSigner sign;

  AcpSecretProver get prover => AcpSecretProver.signing(spki: spki, sign: sign);
  AcpIdentityId get id => AcpIdentityId.of(spki);
}

/// Device storage is separate from preferences sent to the gateway. The key's private part
/// never comes out of the platform implementation.
abstract interface class PromptDeviceStore {
  Future<DeviceSigner> signer();
  Future<String?> readTrust();
  Future<bool> saveTrust(String? expected, String value);
}
