// SSPI's handles, on Windows alone. Nothing here asks for a ticket, so no domain is asked and
// nothing is sent: a login is opened, which finds the logon session, and freed.
@TestOn('windows')
library;

import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/sso/sspi.dart';

void main() {
  test('a login is opened and freed, and freed once', () async {
    for (var i = 0; i < 100; i++) {
      final login = SspiLogin.open('HTTP/nobody.invalid', Uint8List(53));
      expect(login.close(), isTrue, reason: 'Windows knew the handle');
      expect(login.close(), isTrue, reason: 'a second time does nothing');
      await expectLater(login.next(null), throwsStateError);
    }
  });
}
