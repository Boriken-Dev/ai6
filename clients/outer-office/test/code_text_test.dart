@TestOn('vm')
library;

import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/assistant/chat_look.dart';
import 'package:outer_office/theme/oo_code.dart';
import 'package:outer_office/theme/oo_theme.dart';

void main() {
  final sources = [
    for (final file in Directory('lib').listSync(recursive: true))
      if (file is File && file.path.endsWith('.dart'))
        (file.path.replaceAll(r'\', '/'), file.readAsStringSync()),
  ];

  test('no text of the app names the family monospace, which a browser page '
      'does not have', () {
    final named = RegExp('''['"]monospace['"]''');
    expect([
      for (final (path, text) in sources)
        if (path != 'lib/theme/oo_code.dart' && named.hasMatch(text)) path,
    ], isEmpty);
    // The exception is the fallback of the style itself.
    expect(ooCode.fontFamily, ooCodeFamily);
  });

  test('a command to copy is drawn in the font of code', () {
    // caney's CommandLine takes `monospace` where it is given no style.
    final bare = RegExp(r'\bCommandLine\((?![^;]*style: ooCode)');
    expect([
      for (final (path, text) in sources)
        if (bare.hasMatch(text)) path,
    ], isEmpty);
  });

  test('the chat draws code in the font of code, in every theme', () {
    for (final theme in OoThemeId.values) {
      expect(ooChatLook(theme.tokens).codeFont, ooCodeFamily);
    }
  });

  test('the font of code is in the bundle', () {
    final pubspec = File('pubspec.yaml').readAsStringSync();
    for (final asset in ooCodeFontAssets) {
      expect(File(asset).existsSync(), isTrue, reason: asset);
      expect(pubspec, contains('- $asset\n'));
    }
  });
}
