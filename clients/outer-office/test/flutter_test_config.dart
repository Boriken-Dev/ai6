import 'dart:async';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:outer_office/theme/oo_code.dart';

/// Loads the face of code and terminals before the tests of each file. A face that arrives during a test
/// lays text out again after the test's widgets are gone, which fails it. It is read without
/// the test binding, which would answer every HTTP request of the tests that open sockets.
Future<void> testExecutable(FutureOr<void> Function() testMain) async {
  if (!kIsWeb) {
    for (final asset in ooCodeFontAssets) {
      await ui.loadFontFromList(
        File(asset).readAsBytesSync(),
        fontFamily: ooCodeFamily,
      );
    }
    codeFontIsLoaded();
  }
  await testMain();
}
