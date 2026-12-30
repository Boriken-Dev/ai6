import 'package:flutter/services.dart';

/// Where a sign-in's token is kept between starts of the app.
abstract interface class TokenStore {
  /// The token kept for the gateway at [origin], or null.
  Future<String?> read(Uri origin);

  Future<void> write(Uri origin, String token);

  Future<void> delete();
}

/// Android's keystore, through `MainActivity`'s channel. One value, the gateway's origin and
/// its token, so that a token is never sent to another gateway.
class KeystoreTokenStore implements TokenStore {
  const KeystoreTokenStore();

  static const channel = MethodChannel('outer_office/keystore');

  @override
  Future<String?> read(Uri origin) async {
    final kept = await channel.invokeMethod<String>('read');
    final parts = kept?.split('\n');
    return parts != null && parts.length == 2 && parts.first == origin.origin
        ? parts.last
        : null;
  }

  @override
  Future<void> write(Uri origin, String token) =>
      channel.invokeMethod<void>('write', '${origin.origin}\n$token');

  @override
  Future<void> delete() => channel.invokeMethod<void>('delete');
}
