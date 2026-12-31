import 'dart:convert';
import 'dart:io';

import 'package:crypto/crypto.dart';
import 'package:flutter_test/flutter_test.dart';

import '../tool/cdn_files.dart' as cdn;

final locked = 'a' * 40;
final other = 'b' * 40;

void main() {
  late Directory root;
  late String web;
  late String manifest;
  final warnings = <String>[];
  final placed = <(String, String?)>[];
  final engineBytes = utf8.encode('the locked engine');

  String digest(List<int> bytes) => sha256.convert(bytes).toString();

  Map<String, Object> engineFile(String revision, List<int> bytes) => {
    'host': cdn.engineHost,
    'path': '${cdn.enginePrefix(revision)}canvaskit.wasm',
    'sha256': digest(bytes),
    'bytes': bytes.length,
    'licence': 'BSD-3-Clause',
  };

  /// A build of engine [revision], and a list of [engines] in which each has its own
  /// `canvaskit.wasm`.
  void lay({required String revision, required List<String> engines}) {
    File('$web/flutter_bootstrap.js')
      ..createSync(recursive: true)
      ..writeAsStringSync(
        '_flutter.buildConfig = {"engineRevision":"$revision"};',
      );
    File('$web/canvaskit/canvaskit.wasm')
      ..createSync(recursive: true)
      ..writeAsBytesSync(engineBytes);
    File(manifest).writeAsStringSync(
      jsonEncode({
        'engine_revisions': engines,
        'files': [
          for (final engine in engines)
            engineFile(
              engine,
              engine == locked ? engineBytes : utf8.encode('another engine'),
            ),
        ],
      }),
    );
  }

  // The fonts are `caney:fonts`' own work: what is asked of it is recorded.
  Future<void> fill() => cdn.fill(
    web: web,
    deps: 'deps',
    manifestFile: manifest,
    warn: warnings.add,
    fonts: (web, deps) async => placed.add((web, deps)),
  );

  setUp(() {
    root = Directory.systemTemp.createTempSync('cdn_files_test');
    web = '${root.path}/web';
    manifest = '${root.path}/cdn_files.json';
    warnings.clear();
    placed.clear();
  });
  tearDown(() => root.deleteSync(recursive: true));

  test(
    'a build of one engine listed among several fills without a warning',
    () async {
      lay(revision: locked, engines: [locked, other]);
      await fill();
      expect(warnings, isEmpty);
      expect(placed, [(web, 'deps')]);
    },
  );

  test('the build is checked against its own engine\'s files', () async {
    lay(revision: locked, engines: [locked, other]);
    File('$web/canvaskit/canvaskit.wasm').writeAsStringSync('changed');
    await expectLater(fill(), throwsA(isA<cdn.CdnFileError>()));
    expect(placed, isEmpty);
  });

  test('a build of an engine not listed fills with one warning', () async {
    lay(revision: 'c' * 40, engines: [locked, other]);
    await fill();
    expect(warnings, hasLength(1));
    expect(warnings.single, contains('c' * 40));
    expect(placed, hasLength(1));
  });

  test('an engine listed with no files of its own is refused', () async {
    lay(revision: locked, engines: [locked]);
    final listed = jsonDecode(File(manifest).readAsStringSync()) as Map;
    (listed['files'] as List).removeLast();
    File(manifest).writeAsStringSync(jsonEncode(listed));
    await expectLater(fill(), throwsA(isA<cdn.CdnFileError>()));
  });

  test('the fonts\' list names each file of the fonts\' host', () {
    File('${root.path}/fonts.sha256')
        .writeAsStringSync('${'d' * 64}  notosans/v1/slice.woff2\n');
    final file = cdn.fontFiles('${root.path}/fonts.sha256').single;
    expect(
      file.url.toString(),
      'https://fonts.gstatic.com/s/notosans/v1/slice.woff2',
    );
    expect(file.sha256, 'd' * 64);
  });

  test('a list naming one engine_revision is refused', () {
    File(
      manifest,
    ).writeAsStringSync(jsonEncode({'engine_revision': locked, 'files': []}));
    expect(() => cdn.Manifest.read(manifest), throwsA(isA<cdn.CdnFileError>()));
  });
}
