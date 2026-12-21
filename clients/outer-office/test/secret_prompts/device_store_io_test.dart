// The desktop device keeps its trust in a file, and a write made on a stale read does not land.
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/secret_prompts/device_store_io.dart';

void main() {
  test('a trust write is compare-and-set against what was read', () async {
    final dir = Directory.systemTemp.createTempSync('oo-secret-prompts');
    addTearDown(() => dir.deleteSync(recursive: true));
    final store = DesktopPromptDeviceStore(
      '${dir.path}/secret-prompts',
      ai6ctlFromPath: false,
    );
    expect(await store.readTrust(), isNull);
    expect(await store.saveTrust(null, 'one'), isTrue);
    expect(await store.readTrust(), 'one');
    // Another window saved 'two' after this one read 'one'... and this one still holds null.
    expect(await store.saveTrust(null, 'stale'), isFalse);
    expect(await store.saveTrust('one', 'two'), isTrue);
    expect(await store.saveTrust('one', 'three'), isFalse);
    expect(await store.readTrust(), 'two');
  });
}
