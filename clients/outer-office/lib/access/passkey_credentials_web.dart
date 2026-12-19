import 'dart:convert';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'passkey_credentials.dart';

@JS('JSON.parse')
external JSAny? _parse(JSString text);

@JS('JSON.stringify')
external JSString _stringify(JSAny? value);

/// The browser's `navigator.credentials`.
PasskeyCredentials platformPasskeyCredentials() => const _Browser();

class _Browser implements PasskeyCredentials {
  const _Browser();

  JSObject? get _constructor {
    final constructor = globalContext['PublicKeyCredential'];
    return constructor.isA<JSObject>() ? constructor as JSObject : null;
  }

  JSObject? get _container {
    final navigator = globalContext['navigator'];
    if (!navigator.isA<JSObject>()) return null;
    final credentials = (navigator as JSObject)['credentials'];
    return credentials.isA<JSObject>() ? credentials as JSObject : null;
  }

  @override
  bool get available {
    final constructor = _constructor;
    return constructor != null &&
        _container != null &&
        constructor.has('parseRequestOptionsFromJSON') &&
        constructor.has('parseCreationOptionsFromJSON');
  }

  @override
  Future<String> get(String options) =>
      _ask('get', 'parseRequestOptionsFromJSON', options);

  @override
  Future<String> create(String options) =>
      _ask('create', 'parseCreationOptionsFromJSON', options);

  Future<String> _ask(String call, String parse, String options) async {
    final constructor = _constructor;
    final container = _container;
    if (!available || constructor == null || container == null) {
      throw const PasskeyRefused('This browser cannot use passkeys.');
    }
    try {
      // The gateway's options are WebAuthn's JSON, `{"publicKey": {...}}`.
      final decoded = jsonDecode(options);
      final inner = decoded is Map && decoded['publicKey'] is Map
          ? decoded['publicKey']
          : decoded;
      final parsed = constructor.callMethod(
        parse.toJS,
        _parse(jsonEncode(inner).toJS),
      );
      final request = JSObject()..['publicKey'] = parsed;
      final credential = await (container.callMethod(
        call.toJS,
        request,
      ) as JSPromise<JSAny?>).toDart;
      if (!credential.isA<JSObject>()) {
        throw const PasskeyRefused('The device gave no passkey.');
      }
      final json = (credential as JSObject).callMethod('toJSON'.toJS);
      return _stringify(json).toDart;
    } on PasskeyRefused {
      rethrow;
    } on Object catch (error) {
      throw PasskeyRefused(_words(error));
    }
  }

  /// What the browser said, in short: a cancelled prompt is `NotAllowedError`.
  String _words(Object error) => error.toString().contains('NotAllowedError')
      ? 'The passkey prompt was cancelled or timed out.'
      : 'The device could not use a passkey.';
}
