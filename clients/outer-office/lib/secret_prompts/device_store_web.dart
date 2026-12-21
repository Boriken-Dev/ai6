import 'dart:async';
import 'dart:js_interop';

import 'package:web/web.dart' as web;

import 'device.dart';

@JS()
extension type _KeyPair._(JSObject _) implements JSObject {
  external web.CryptoKey get privateKey;
  external web.CryptoKey get publicKey;
}

@JS()
extension type _EcParameters._(JSObject _) implements JSObject {
  external factory _EcParameters({String name, String namedCurve});
}

@JS()
extension type _SignParameters._(JSObject _) implements JSObject {
  external factory _SignParameters({String name, String hash});
}

PromptDeviceStore createStore({required bool ai6ctlFromPath}) =>
    BrowserPromptDeviceStore();

class BrowserPromptDeviceStore implements PromptDeviceStore {
  static const _database = 'outer-office-secret-prompts';
  static const _store = 'device';
  static const _key = 'p256';
  static const _trust = 'trust';

  Future<JSAny?> _result(web.IDBRequest request) {
    final done = Completer<JSAny?>();
    request.onsuccess = ((web.Event _) => done.complete(request.result)).toJS;
    request.onerror = ((web.Event _) => done.completeError(
      StateError('Browser device storage failed.'),
    )).toJS;
    return done.future;
  }

  Future<web.IDBDatabase> _open() async {
    final request = web.window.indexedDB.open(_database, 1);
    request.onupgradeneeded = ((web.Event _) {
      (request.result as web.IDBDatabase).createObjectStore(_store);
    }).toJS;
    return (await _result(request)) as web.IDBDatabase;
  }

  Future<JSAny?> _read(web.IDBDatabase db, String name) => _result(
    db.transaction(_store.toJS, 'readonly').objectStore(_store).get(name.toJS),
  );

  /// Add-only, with the completion event awaited. If two tabs create a key at once, the loser
  /// reads the winner's key instead of replacing it.
  Future<void> _add(web.IDBDatabase db, _KeyPair pair) async {
    final tx = db.transaction(_store.toJS, 'readwrite');
    final done = Completer<void>();
    tx.oncomplete = ((web.Event _) => done.complete()).toJS;
    tx.onabort = ((web.Event _) => done.completeError(
      StateError('Browser key storage failed.'),
    )).toJS;
    tx.objectStore(_store).add(pair, _key.toJS);
    await done.future;
  }

  @override
  Future<DeviceSigner> signer() async {
    final db = await _open();
    try {
      final subtle = web.window.crypto.subtle;
      var held = await _read(db, _key);
      if (held == null) {
        final made = await subtle
            .generateKey(
              _EcParameters(name: 'ECDSA', namedCurve: 'P-256'),
              false, // The private key cannot be extracted, including after an IndexedDB round trip.
              ['sign'.toJS, 'verify'.toJS].toJS,
            )
            .toDart;
        try {
          await _add(db, made as _KeyPair);
        } on Object {
          /* Another tab may have created the key. Read it below. */
        }
        held = await _read(db, _key);
      }
      if (held == null) {
        throw StateError('The browser did not keep the device key.');
      }
      final pair = held as _KeyPair;
      if (pair.privateKey.extractable) {
        throw StateError('The browser device key is extractable.');
      }
      final exported = await subtle.exportKey('spki', pair.publicKey).toDart;
      final spki = (exported as JSArrayBuffer).toDart.asUint8List();
      return DeviceSigner(spki, (message) async {
        final signed = await subtle
            .sign(
              _SignParameters(name: 'ECDSA', hash: 'SHA-256'),
              pair.privateKey,
              message.toJS,
            )
            .toDart;
        return (signed as JSArrayBuffer).toDart.asUint8List();
      });
    } finally {
      db.close();
    }
  }

  @override
  Future<String?> readTrust() async {
    final db = await _open();
    try {
      return (await _read(db, _trust) as JSString?)?.toDart;
    } finally {
      db.close();
    }
  }

  @override
  Future<bool> saveTrust(String? expected, String value) async {
    final db = await _open();
    try {
      final tx = db.transaction(_store.toJS, 'readwrite');
      final store = tx.objectStore(_store);
      final done = Completer<bool>();
      var changed = false;
      tx.oncomplete = ((web.Event _) => done.complete(changed)).toJS;
      tx.onabort = ((web.Event _) => done.completeError(
        StateError('Browser trust storage failed.'),
      )).toJS;
      final read = store.get(_trust.toJS);
      // The comparison and write happen during a single active transaction (no async gap).
      read.onsuccess = ((web.Event _) {
        if ((read.result as JSString?)?.toDart == expected) {
          changed = true;
          store.put(value.toJS, _trust.toJS);
        }
      }).toJS;
      return await done.future;
    } finally {
      db.close();
    }
  }
}
