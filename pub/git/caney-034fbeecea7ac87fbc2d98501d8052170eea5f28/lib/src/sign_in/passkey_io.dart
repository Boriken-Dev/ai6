import 'dart:io' show Platform;

import 'passkey.dart';
import 'passkey_macos.dart';
import 'passkey_stub.dart' as stub;
import 'passkey_windows.dart';
import 'passkey_windows_native.dart';

/// Windows: webauthn.dll; macOS: AuthenticationServices; Linux has no platform API, so it is not available.
PasskeyAuthenticator createAuthenticator() {
  if (Platform.isWindows) {
    return WindowsPasskeys(available: webAuthnPresent(), call: callWebAuthn);
  }
  if (Platform.isMacOS) return MacosPasskeys();
  return stub.createAuthenticator();
}
