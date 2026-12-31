import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:caney/licenses.dart' show addLicenses;

/// Hosts the web app must not reach unless a deployment opts in.
const cdnHosts = [
  'gstatic.com',
  'googleapis.com',
  'unpkg.com',
  'jsdelivr.net',
  'cdnjs.cloudflare.com',
  'cloudflare.com',
  'googleusercontent.com',
];

/// The engine origins by `[assets] cdn` value, as `web/flutter_bootstrap.js` declares them.
Map<String, dynamic> origins(String bootstrap) {
  final match = RegExp(
    r'const ooOrigins = (\{.*?\n\});',
    dotAll: true,
  ).firstMatch(bootstrap);
  expect(match, isNotNull, reason: 'flutter_bootstrap.js declares ooOrigins');
  return jsonDecode(match!.group(1)!) as Map<String, dynamic>;
}

/// Where the default build serves the engine's fallback fonts.
const fallbackBase = 'assets/fonts/fallback/';

bool local(Object? url) =>
    url is String && !url.contains('//') && !url.contains(':');

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final bootstrap = File('web/flutter_bootstrap.js').readAsStringSync();

  test('by default the web engine loads only from its own origin', () {
    final byValue = origins(bootstrap);
    expect(byValue.keys, ['none', 'fonts', 'all']);
    final none = byValue['none'] as Map<String, dynamic>;
    expect(local(none['canvasKitBaseUrl']), isTrue);
    expect(local(none['fontFallbackBaseUrl']), isTrue);
    final fonts = byValue['fonts'] as Map<String, dynamic>;
    expect(local(fonts['canvasKitBaseUrl']), isTrue);
    expect(fonts.containsKey('fontFallbackBaseUrl'), isFalse);
    expect(byValue['all'], isEmpty);
    // Every path that cannot read a valid value falls back to none.
    expect(
      RegExp(r"return 'none';").allMatches(bootstrap).length,
      greaterThanOrEqualTo(2),
    );
    // None takes the build's own files; fonts and all take Flutter's CDN defaults.
    expect(
      bootstrap,
      contains("engineFiles: cdn === 'none' ? 'build' : 'cdn'"),
    );
    expect(bootstrap, contains('config: ooOrigins[cdn]'));
    expect(bootstrap, isNot(contains('caney-engine-source')));
    expect(none['fontFallbackBaseUrl'], fallbackBase);
  });

  test('every fallback font is listed with its digest', () {
    final fonts = {
      for (final line in File('tool/fonts.sha256').readAsLinesSync())
        line.substring(66): line.substring(0, 64),
    };
    expect(fonts.length, greaterThan(700));
    for (final digest in fonts.values) {
      expect(digest, matches(RegExp(r'^[0-9a-f]{64}$')));
    }
    for (final family in [
      'roboto/',
      'notosans/',
      'notosansarabic/',
      'notosanshebrew/',
      'notosansdevanagari/',
      'notosansthai/',
      'notosanssc/',
      'notosanstc/',
      'notosansjp/',
      'notosanskr/',
      'notocoloremoji/',
    ]) {
      expect(
        fonts.keys.where((path) => path.startsWith(family)),
        isNotEmpty,
        reason: family,
      );
    }
  });

  test('each engine listed has its own files, and only engines are listed', () {
    final manifest = jsonDecode(
      File('tool/cdn_files.json').readAsStringSync(),
    ) as Map<String, dynamic>;
    final files = (manifest['files'] as List<dynamic>)
        .cast<Map<String, dynamic>>();
    final revisions = (manifest['engine_revisions'] as List<dynamic>)
        .cast<String>();
    expect(revisions, isNotEmpty);
    for (final file in files) {
      expect(file['host'], 'www.gstatic.com');
      expect(
        revisions.where(
          (revision) => (file['path'] as String).startsWith(
            '/flutter-canvaskit/$revision/',
          ),
        ),
        hasLength(1),
        reason: '${file['path']} belongs to one engine listed',
      );
      expect(file['licence'], 'BSD-3-Clause');
    }
    for (final revision in revisions) {
      expect(
        files.where(
          (file) => (file['path'] as String).startsWith(
            '/flutter-canvaskit/$revision/',
          ),
        ),
        isNotEmpty,
        reason: 'engine $revision has its files',
      );
    }
  });

  test('the page and its web files name no CDN host', () {
    for (final file in Directory('web').listSync(recursive: true)) {
      if (file is! File || !RegExp(r'\.(html|js|json)$').hasMatch(file.path)) {
        continue;
      }
      final text = file.readAsStringSync();
      for (final host in cdnHosts) {
        expect(text, isNot(contains(host)), reason: '${file.path}: $host');
      }
    }
    final index = File('web/index.html').readAsStringSync();
    expect(
      RegExp(r'''(src|href)\s*=\s*["'](https?:)?//''').hasMatch(index),
      isFalse,
      reason: 'index.html loads nothing from another origin',
    );
  });

  test('the engine finds its default font in the bundle', () async {
    final manifest = jsonDecode(
      await rootBundle.loadString('FontManifest.json'),
    ) as List<dynamic>;
    final roboto = manifest.cast<Map<String, dynamic>>().singleWhere(
      (family) => family['family'] == 'Roboto',
    );
    expect(roboto['fonts'], hasLength(3));
    final cinzel = manifest.cast<Map<String, dynamic>>().singleWhere(
      (family) => family['family'] == 'Cinzel',
    );
    expect(cinzel['fonts'], hasLength(2));
    LicenseRegistry.reset();
    addLicenses('assets/native_notices.txt');
    final named = [
      for (final entry in await LicenseRegistry.licenses.toList())
        ...entry.packages,
    ];
    expect(
      named,
      containsAll([
        'Roboto',
        'Cinzel',
        'Source Code Pro',
        'Noto fonts',
        // Crates of the native libraries and of the web module.
        'guatiao',
        'guatiao-serde',
      ]),
    );
    expect(
      File('pubspec.lock').readAsStringSync(),
      isNot(contains('google_fonts')),
    );
  });

  final built = File('build/web/flutter_bootstrap.js');
  test(
    'a web build serves the engine itself and keeps the default',
    () {
      final output = built.readAsStringSync();
      expect(origins(output), origins(bootstrap));
      expect(output, contains("engineFiles: cdn === 'none' ? 'build' : 'cdn'"));
      expect(output, contains('config: ooOrigins[cdn]'));
      expect(File('build/web/canvaskit/canvaskit.wasm').existsSync(), isTrue);
      expect(File('build/web/canvaskit/skwasm.wasm').existsSync(), isTrue);
      final index = File('build/web/index.html').readAsStringSync();
      for (final host in cdnHosts) {
        expect(index, isNot(contains(host)), reason: host);
      }
      // tool/cdn_files.dart fill puts the fallback fonts into the build.
      for (final line in File('tool/fonts.sha256').readAsLinesSync()) {
        final font = 'build/web/assets/fonts/fallback/${line.substring(66)}';
        expect(File(font).existsSync(), isTrue, reason: font);
      }
    },
    skip: built.existsSync()
        ? false
        : 'no build/web: run flutter build web first',
  );
}
