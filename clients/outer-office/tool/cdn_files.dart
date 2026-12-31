// Files the web app would otherwise fetch from a CDN. The engine's own, those under
// `/flutter-canvaskit/<revision>/`, are listed in `tool/cdn_files.json` for each engine it
// names in `engine_revisions`. The fallback fonts, which serve every engine, are
// `caney:fonts`' to place, each held to its line of `tool/fonts.sha256`.
//
//   dart run tool/cdn_files.dart fill [--deps DIR] [--web build/web]
//     Checks the build's own engine files against its engine's entry (a build of an engine
//     not listed is warned about) and has `caney:fonts` put the fallback fonts into the
//     build. Run it after `flutter build web`. With --deps, the fonts come from DIR/cdn
//     (a checkout of the repository's `deps` branch); otherwise they are downloaded.
//   dart run tool/cdn_files.dart mirror --out DIR [--deps DIR]
//     Writes every file of both lists to DIR/<host>/<path>: the `cdn/` directory of `deps`.
//   dart run tool/cdn_files.dart update [--web build/web] [--extra FILE]
//     Rebuilds the list for the build's engine alone: the engine files of the build, and the
//     URLs in FILE (one per line), downloading each once to hash it.
//   dart run tool/cdn_files.dart add [--web build/web] [--extra FILE]
//     As update, keeping the other engines listed: the files of the build's engine are
//     replaced, and only those not listed yet are downloaded.
//
// After a Flutter update the fonts' list is written anew, and its diff is the review:
//   dart run caney:fonts --to build/web --no-monospace --digests tool/fonts.sha256 \
//     --write-digests --yes

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data' show BytesBuilder;

import 'package:crypto/crypto.dart';

const manifestPath = 'tool/cdn_files.json';

/// The fallback fonts' SHA-256s, as `sha256sum` writes them.
const fontsList = 'tool/fonts.sha256';

const fontsHost = 'fonts.gstatic.com';
const engineHost = 'www.gstatic.com';

Future<void> main(List<String> arguments) async {
  if (arguments.isEmpty) return usage();
  final options = <String, String>{};
  for (var i = 1; i < arguments.length; i += 2) {
    if (!arguments[i].startsWith('--') || i + 1 >= arguments.length) {
      return usage();
    }
    options[arguments[i].substring(2)] = arguments[i + 1];
  }
  try {
    switch (arguments.first) {
      case 'fill':
        await fill(web: options['web'] ?? 'build/web', deps: options['deps']);
      case 'mirror':
        final out = options['out'];
        if (out == null) return usage();
        await mirror(out: out, deps: options['deps']);
      case 'update' || 'add':
        await update(
          web: options['web'] ?? 'build/web',
          extra: options['extra'],
          keepOthers: arguments.first == 'add',
        );
      default:
        return usage();
    }
  } on CdnFileError catch (error) {
    stderr.writeln(error.message);
    exitCode = 1;
  } finally {
    _client.close(force: true);
  }
}

void usage() {
  stderr.writeln(
    'usage: dart run tool/cdn_files.dart fill [--deps DIR] [--web DIR]\n'
    '       dart run tool/cdn_files.dart mirror --out DIR [--deps DIR]\n'
    '       dart run tool/cdn_files.dart update|add [--web DIR] [--extra FILE]',
  );
  exitCode = 64;
}

class CdnFileError implements Exception {
  CdnFileError(this.message);

  final String message;
}

class NotServed extends CdnFileError {
  NotServed(super.message);
}

/// One file a CDN serves: where it lives there, its digest and size, and its licence.
class CdnFile {
  CdnFile({
    required this.host,
    required this.path,
    required this.sha256,
    required this.bytes,
    required this.licence,
  });

  factory CdnFile.fromJson(Map<String, dynamic> json) => CdnFile(
    host: json['host'] as String,
    path: json['path'] as String,
    sha256: json['sha256'] as String,
    bytes: json['bytes'] as int,
    licence: json['licence'] as String,
  );

  final String host;
  final String path;
  final String sha256;
  final int bytes;
  final String licence;

  Uri get url => Uri.https(host, path);

  Map<String, dynamic> toJson() => {
    'host': host,
    'path': path,
    'sha256': sha256,
    'bytes': bytes,
    'licence': licence,
  };
}

class Manifest {
  Manifest(this.engineRevisions, this.files);

  factory Manifest.read([String path = manifestPath]) {
    final json =
        jsonDecode(File(path).readAsStringSync()) as Map<String, dynamic>;
    final revisions = json['engine_revisions'];
    if (revisions is! List ||
        revisions.isEmpty ||
        revisions.any((r) => r is! String)) {
      throw CdnFileError('$path: engine_revisions is not a list of revisions.');
    }
    return Manifest(revisions.cast<String>(), [
      for (final file in json['files'] as List<dynamic>)
        CdnFile.fromJson(file as Map<String, dynamic>),
    ]);
  }

  final List<String> engineRevisions;
  final List<CdnFile> files;

  /// The engine's own files, which its build holds under `canvaskit/`.
  List<CdnFile> engineFiles(String revision) => [
    for (final file in files)
      if (file.host == engineHost &&
          file.path.startsWith(enginePrefix(revision)))
        file,
  ];

  void write([String path = manifestPath]) {
    final text = const JsonEncoder.withIndent('  ').convert({
      'engine_revisions': engineRevisions,
      'files': [for (final file in files) file.toJson()],
    });
    File(path).writeAsStringSync('$text\n');
  }
}

/// Where the engine `revision` keeps its files on [engineHost].
String enginePrefix(String revision) => '/flutter-canvaskit/$revision/';

/// The engine revision a web build loads, from its `flutter_bootstrap.js`.
String buildEngineRevision(String web) {
  final bootstrap = File('$web/flutter_bootstrap.js');
  if (!bootstrap.existsSync()) {
    throw CdnFileError(
      'No $web/flutter_bootstrap.js: run flutter build web first.',
    );
  }
  final match = RegExp(r'"engineRevision":"([0-9a-f]{40})"')
      .firstMatch(bootstrap.readAsStringSync());
  if (match == null) {
    throw CdnFileError('$web/flutter_bootstrap.js names no engine revision.');
  }
  return match.group(1)!;
}

final _client = HttpClient()..connectionTimeout = const Duration(seconds: 30);

Future<List<int>> download(Uri url) async {
  for (var attempt = 1; ; attempt++) {
    try {
      final response = await (await _client.getUrl(url)).close();
      final body = await response.fold<BytesBuilder>(
        BytesBuilder(copy: false),
        (builder, chunk) => builder..add(chunk),
      );
      if (response.statusCode == 404) throw NotServed('$url answered 404.');
      if (response.statusCode != 200) {
        throw CdnFileError('$url answered ${response.statusCode}.');
      }
      return body.takeBytes();
    } on IOException catch (error) {
      if (attempt == 3) throw CdnFileError('$url could not be fetched: $error');
    }
  }
}

/// The file's bytes, from the deps checkout when given and holding it, else downloaded;
/// refused unless they match the listed digest.
Future<List<int>> obtain(CdnFile file, String? deps) async {
  final local = deps == null
      ? null
      : File('$deps/cdn/${file.host}${file.path}');
  final bytes = local != null && local.existsSync()
      ? await local.readAsBytes()
      : await download(file.url);
  final digest = sha256.convert(bytes).toString();
  if (digest != file.sha256) {
    throw CdnFileError(
      '${file.url}: SHA-256 $digest, the list says ${file.sha256}.',
    );
  }
  return bytes;
}

/// Runs [action] over [items], [width] at a time.
Future<void> pool<T>(
  List<T> items,
  Future<void> Function(T) action, {
  int width = 8,
}) async {
  var next = 0;
  Future<void> worker() async {
    while (next < items.length) {
      await action(items[next++]);
    }
  }

  await Future.wait([for (var i = 0; i < width; i++) worker()]);
}

/// Has `caney:fonts` put the fallback fonts into [web], from [deps] when given.
Future<void> placeFonts(String web, String? deps) async {
  final process = await Process.start(Platform.resolvedExecutable, [
    'run',
    'caney:fonts',
    '--to',
    web,
    if (deps != null) ...['--from', '$deps/cdn/$fontsHost/s'],
    '--digests',
    fontsList,
    // Code is drawn in the app's own face (lib/theme/oo_code.dart).
    '--no-monospace',
    '--yes',
  ], mode: ProcessStartMode.inheritStdio);
  if (await process.exitCode != 0) {
    throw CdnFileError('caney:fonts did not place every font (above).');
  }
}

Future<void> fill({
  required String web,
  String? deps,
  String manifestFile = manifestPath,
  void Function(String) warn = _warn,
  Future<void> Function(String web, String? deps) fonts = placeFonts,
}) async {
  final manifest = Manifest.read(manifestFile);
  final revision = buildEngineRevision(web);
  // An engine not listed still serves its own CanvasKit, so the build goes on and says so.
  final listed = manifest.engineRevisions.contains(revision);
  if (!listed) {
    warn(
      'warning: the build is engine $revision, which $manifestFile does not list '
      '(${manifest.engineRevisions.join(', ')}); run the add command for this build.',
    );
  }
  final engineFiles = listed
      ? manifest.engineFiles(revision)
      : const <CdnFile>[];
  if (listed && engineFiles.isEmpty) {
    throw CdnFileError(
      '$manifestFile lists engine $revision with no files of its own.',
    );
  }
  for (final file in engineFiles) {
    final relative = file.path.substring(enginePrefix(revision).length);
    final built = File('$web/canvaskit/$relative');
    if (!built.existsSync()) {
      throw CdnFileError('$web/canvaskit/$relative is missing from the build.');
    }
    final digest = sha256.convert(await built.readAsBytes()).toString();
    if (digest != file.sha256) {
      throw CdnFileError(
        '$web/canvaskit/$relative differs from the engine on $engineHost.',
      );
    }
  }
  stdout.writeln('${engineFiles.length} engine files match.');
  await fonts(web, deps);
}

void _warn(String message) => stderr.writeln(message);

/// The fallback fonts [list] names, as files of their host.
List<CdnFile> fontFiles([String list = fontsList]) => [
  for (final line in File(list).readAsLinesSync())
    if (line.trim().split('  ') case [final digest, final path])
      CdnFile(
        host: fontsHost,
        path: '/s/$path',
        sha256: digest,
        bytes: 0,
        licence: 'OFL-1.1',
      ),
];

Future<void> mirror({required String out, String? deps}) async {
  final files = [...Manifest.read().files, ...fontFiles()];
  await pool(files, (file) async {
    final target = File('$out/${file.host}${file.path}');
    await target.parent.create(recursive: true);
    await target.writeAsBytes(await obtain(file, deps));
  });
  stdout.writeln('Mirrored ${files.length} files into $out.');
}

Future<void> update({
  required String web,
  String? extra,
  bool keepOthers = false,
}) async {
  final revision = buildEngineRevision(web);
  final listed = keepOthers ? Manifest.read() : Manifest(const [], const []);
  // What `add` keeps: every listed file but this engine's own, which the build replaces.
  final ownFiles = listed.engineFiles(revision).toSet();
  final kept = [
    for (final file in listed.files)
      if (!ownFiles.contains(file)) file,
  ];
  final wanted = <(String, String, String)>[
    for (final entity in Directory('$web/canvaskit').listSync(recursive: true))
      if (entity is File)
        (
          engineHost,
          '/flutter-canvaskit/$revision/'
              '${entity.path.substring('$web/canvaskit/'.length).replaceAll(r'\', '/')}',
          'BSD-3-Clause',
        ),
    if (extra != null)
      for (final line in File(extra).readAsLinesSync())
        if (line.trim().isNotEmpty)
          (
            Uri.parse(line.trim()).host,
            Uri.parse(line.trim()).path,
            'see host',
          ),
  ];
  final seen = {for (final file in kept) '${file.host}${file.path}'};
  final skipped = <String>[];
  final files = [...kept];
  await pool(wanted, (entry) async {
    final (host, path, licence) = entry;
    if (!seen.add('$host$path')) return;
    final List<int> bytes;
    try {
      bytes = await download(Uri.https(host, path));
    } on NotServed {
      // The build ships files the CDN does not serve (the engine's debug symbols).
      if (host == engineHost) {
        skipped.add(path);
        return;
      }
      rethrow;
    }
    files.add(
      CdnFile(
        host: host,
        path: path,
        sha256: sha256.convert(bytes).toString(),
        bytes: bytes.length,
        licence: licence,
      ),
    );
  });
  files.sort((a, b) => '${a.host}${a.path}'.compareTo('${b.host}${b.path}'));
  final revisions = {...listed.engineRevisions, revision}.toList()..sort();
  Manifest(revisions, files).write();
  final total = files.fold(0, (sum, file) => sum + file.bytes);
  stdout.writeln(
    'Listed ${files.length} files, ${(total / 1048576).toStringAsFixed(1)} MiB, '
    'for engines ${revisions.join(', ')}; not on $engineHost: ${skipped.join(', ')}.',
  );
}
