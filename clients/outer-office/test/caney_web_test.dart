import 'dart:io';
import 'dart:convert';
import 'dart:ui' show Color;

import 'package:caney/testing.dart' show pageWithLookGrounds;
import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/theme/oo_looks.dart';
import 'package:outer_office/theme/oo_tokens.dart';

/// What `dart run caney:web --check` compares: the shared files with LF line endings.
const shared = [
  'caney_bootstrap.js',
  'caney_mode.js',
  'caney_splash.css',
  'caney_splash.js',
];

String lf(String text) => text.replaceAll('\r\n', '\n');

void main() {
  test(
    'web/ holds the shared web files of the caney it is pinned to',
    () async {
      // The package's folder, as the package configuration the tests run with names it.
      final configuration = jsonDecode(
        File('.dart_tool/package_config.json').readAsStringSync(),
      ) as Map<String, dynamic>;
      final caney = (configuration['packages'] as List<dynamic>)
          .cast<Map<String, dynamic>>()
          .singleWhere((package) => package['name'] == 'caney');
      final root = Directory('.dart_tool').uri
          .resolve(caney['rootUri'] as String);
      final source = root.resolve('tool/web/');
      for (final name in shared) {
        final mine = File('web/$name');
        expect(mine.existsSync(), isTrue, reason: '$name is missing');
        expect(
          lf(mine.readAsStringSync()),
          lf(File.fromUri(source.resolve(name)).readAsStringSync()),
          reason: '$name differs; run `dart run caney:web --to web`',
        );
      }
    },
  );

  test('the page loads caney\'s start before its own', () {
    final html = File('web/index.html').readAsStringSync();
    final order = RegExp(r'<script src="([^"]*)"')
        .allMatches(html)
        .map((match) => match.group(1))
        .toList();
    expect(order, [
      'oo_base.js',
      'caney_mode.js',
      'caney_splash.js',
      'caney_bootstrap.js',
      'flutter_bootstrap.js',
    ]);
    expect(html, contains('href="caney_splash.css"'));
    expect(html, contains('id="caney-splash"'));
    // The engine, the app's wasm and the start-up files are the build's own.
    expect(html, contains('href="ai6_guatiao.wasm"'));
    expect(html, isNot(contains('//cdn')));
    final start = File('web/flutter_bootstrap.js').readAsStringSync();
    expect(start, contains('{{flutter_js}}'));
    expect(start, contains('{{flutter_build_config}}'));
    expect(start, isNot(contains('_flutter.loader.load')));
    // A start that fails is caney's splash to say, in this app's words; the page leaves no
    // handling of its own and no rejection unhandled.
    expect(start, isNot(contains('ooStartFailed')));
    expect(start, isNot(contains("addEventListener('error'")));
    expect(start, contains('.catch(() => {})'));
    for (final attribute in ['failed', 'slow', 'reload']) {
      expect(html, contains('data-text-$attribute="'));
    }
    expect(html, isNot(contains('data-slow-seconds')));
  });

  test('the page has the grounds of the looks, Office first', () {
    // After a change of them: flutter test --dart-define=write=true test/caney_web_test.dart
    final page = File('web/index.html');
    final written = pageWithLookGrounds(lf(page.readAsStringSync()), ooLooks());
    if (const bool.fromEnvironment('write')) page.writeAsStringSync(written);
    expect(lf(page.readAsStringSync()), written);
    expect(written, contains('content=\'[["office",'));
    // Nothing of ours is painted over them.
    expect(written, isNot(contains('background')));
    expect(written, isNot(contains('--caney-splash-bg')));
  });

  test('the splash has the Office look\'s colours on the side of the mode kept', () {
    final html = File('web/index.html').readAsStringSync();
    // Before the style sheet that reads what it sets, after the base its key is made of.
    expect(
      html.indexOf('caney_mode.js'),
      lessThan(html.indexOf('href="caney_splash.css"')),
    );
    // The page's policy runs no script of its own.
    expect(RegExp(r'<script(?![^>]*\bsrc=)').hasMatch(html), isFalse);
    String block(String selector) {
      final at = html.indexOf(selector);
      expect(at, isNonNegative, reason: selector);
      return html.substring(at, html.indexOf('}', at));
    }

    String hex(Color colour) =>
        '#${(colour.toARGB32() & 0xFFFFFF).toRadixString(16).padLeft(6, '0')}';
    for (final (selectors, tokens) in [
      ([':root, :root[data-caney-mode="light"] {'], ooOfficeLight),
      (
        [
          '@media (prefers-color-scheme: dark) {',
          ':root[data-caney-mode="dark"] {',
        ],
        ooOfficeDark,
      ),
    ]) {
      for (final selector in selectors) {
        final style = block(selector);
        for (final (name, colour) in [
          ('caney-splash-fg', tokens.text),
          ('caney-splash-mark', tokens.accent),
          ('caney-splash-track', tokens.border),
          ('caney-splash-bar', tokens.accent),
        ]) {
          expect(style, contains('--$name: ${hex(colour)};'), reason: selector);
        }
      }
    }
  });

  test('our start declares no name that caney\'s files have', () {
    Set<String> names(RegExp pattern, String text) => {
      for (final match in pattern.allMatches(text))
        (match.group(1) ?? match.group(2))!,
    };
    final ours = names(
      RegExp(
        r'^(?:(?:async )?function|const|let|var) (\w+)|^window\.(\w+) =',
        multiLine: true,
      ),
      lf(File('web/flutter_bootstrap.js').readAsStringSync()),
    );
    // Whether a page starts views is caney's to decide, in its own file.
    final caneys = names(
      RegExp(r'\b(?:function|const|let|var) (\w+)|window\.(\w+) ='),
      [
        for (final name in shared)
          if (name.endsWith('.js')) File('web/$name').readAsStringSync(),
      ].join('\n'),
    );
    expect(ours, containsAll(['ooConfig', 'ooStart']));
    expect(caneys, containsAll(['viewsReason', 'caneyStart']));
    expect(ours.intersection(caneys), isEmpty);
  });
}
