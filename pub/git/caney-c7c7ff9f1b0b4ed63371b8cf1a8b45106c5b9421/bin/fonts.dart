// Puts the fonts the web engine falls back to into an app's `web/`, so its build has them and a page asks Google for none,
// and a monospace face, which a page has not. The list is that of the engine of the app's own Flutter. Files already there
// are left; nothing is written without --yes.
//
//   dart run caney:fonts [--to web] [--only <name>,...] [--no-roboto] [--no-monospace] [--from <address or folder>]
//                        [--flutter <root>] [--digests <file> [--write-digests]] [--yes]
import 'dart:convert';
import 'dart:io';
import 'dart:isolate';
import 'dart:typed_data';

import 'package:crypto/crypto.dart' show sha256;

const _host = 'https://fonts.gstatic.com/s/';

/// A monospace face for a page: its files by the names they have in the app, each with its name at [address] and its
/// SHA-256.
class MonoFace {
  const MonoFace({
    required this.name,
    required this.holder,
    required this.address,
    required this.files,
  });

  final String name;

  /// The copyright line of its licence, the SIL OFL 1.1.
  final String holder;
  final String address;
  final Map<String, ({String name, String sha256})> files;
}

/// JetBrains Mono 2.304 without ligatures, at the commit of that tag.
const monoFace = MonoFace(
  name: 'JetBrains Mono',
  holder: 'Copyright 2020 The JetBrains Mono Project Authors (https://github.com/JetBrains/JetBrainsMono)',
  address: 'https://raw.githubusercontent.com/JetBrains/JetBrainsMono/cd5227bd1f61dff3bbd6c814ceaf7ffd95e947d9/fonts/ttf/',
  files: {
    'regular.ttf': (
      name: 'JetBrainsMonoNL-Regular.ttf',
      sha256:
          'fb3b2575d7b0657359707993288f12a7360344d39387bb26050e276d61f6bd2a',
    ),
    'bold.ttf': (
      name: 'JetBrainsMonoNL-Bold.ttf',
      sha256:
          '0198e841824025f8876e5c297f0b9b497ee8d6eb9969710a3328e1303f996ec3',
    ),
  },
);

/// The face's folder beside `fallback/`, and what its lines of a list of digests begin with.
const _faceFolder = 'monospace/';

const _usage =
    '''
Usage: dart run caney:fonts [options]

  --to FOLDER       the app's web folder (default: web); the files go to FOLDER/assets/fonts/fallback/
  --only NAMES      some scripts (arabic, jp, emoji) or languages (ja, zh-HK) of the list, and Roboto; monospace: none
  --no-roboto       without Roboto, for an app with a font family of that very name in its pubspec.yaml
  --no-monospace    without the monospace face, FOLDER/assets/fonts/monospace/, for an app that writes none
  --from SOURCE     an address, or a folder with the files by the same paths (default: $_host,
                    and the monospace face from where its own project keeps it)
  --flutter ROOT    the Flutter whose engine says which files there are (default: the app's)
  --digests FILE    their SHA-256 as sha256sum writes it: a file that differs or is not listed is not placed
  --write-digests   with --yes: writes FILE for the files taken, in place of checking them against it
  --yes             fetch or copy; without it nothing is written''';

class _Fault implements Exception {
  _Fault(this.message);

  final String message;
}

class _Request {
  String to = 'web';
  String from = _host;
  String? flutter;
  String? digests;
  bool writeDigests = false;
  bool yes = false;
  bool roboto = true;
  bool monospace = true;
  final only = <String>[];
}

_Request _parse(List<String> arguments) {
  final request = _Request();
  for (var i = 0; i < arguments.length; i++) {
    final argument = arguments[i];
    String value() => i + 1 < arguments.length
        ? arguments[++i]
        : throw _Fault('Missing value after $argument\n$_usage');
    switch (argument) {
      case '--to':
        request.to = value();
      case '--only':
        request.only.addAll(
          value().split(',').map((each) => each.trim()).where((e) => e != ''),
        );
      case '--from':
        request.from = value();
      case '--flutter':
        request.flutter = value();
      case '--digests':
        request.digests = value();
      case '--write-digests':
        request.writeDigests = true;
      case '--no-roboto':
        request.roboto = false;
      case '--no-monospace':
        request.monospace = false;
      case '--yes':
        request.yes = true;
      default:
        throw _Fault('Unknown argument $argument\n$_usage');
    }
  }
  if (request.writeDigests && request.digests == null) {
    throw _Fault('--write-digests needs --digests FILE\n$_usage');
  }
  return request;
}

Future<Directory> _flutterRoot(String? named) async {
  if (named != null) return Directory(named);
  // As the app resolves it, which is the Flutter its build is made with.
  final library = await Isolate.resolvePackageUri(
    Uri.parse('package:flutter/flutter.dart'),
  );
  if (library == null) {
    throw _Fault('Could not resolve package:flutter: name it with --flutter.');
  }
  return Directory.fromUri(library.resolve('../../..'));
}

/// The sources of the web engine of [flutter].
Directory _webEngine(Directory flutter) => ['_engine/engine', 'ui/src/engine']
    .map(
      (each) =>
          Directory('${flutter.path}/bin/cache/flutter_web_sdk/lib/$each'),
    )
    .firstWhere(
      (each) => each.existsSync(),
      orElse: () => throw FileSystemException(
        'The web engine of this Flutter is not in the SDK; run `flutter precache --web`',
        flutter.path,
      ),
    );

/// Each file the engine of [flutter] can ask for, by its path and in that order, with the family it is of: `Noto Sans JP`
/// for all its slices.
Map<String, String> _families(Directory flutter) {
  final engine = _webEngine(flutter).path;
  final data = File('$engine/font_fallback_data.dart').readAsStringSync();
  final roboto = File('$engine/primitives/font_collection.dart')
      .readAsStringSync();
  final files = {
    for (final match in RegExp(r"'([a-z0-9]+/v\d+/[^']+)'").allMatches(data))
      match[1]!,
    for (final match in RegExp(
      r"resolve\('([a-z0-9]+/v\d+/[^']+)'\)",
    ).allMatches(roboto))
      match[1]!,
  }.toList()..sort();
  if (files.isEmpty) {
    throw _Fault('No font files found in the engine of ${flutter.path}');
  }
  final named = {
    for (final match in RegExp(
      r"NotoFont\(\s*'([^']+?)(?: \d+)?',\s*'([^']+)'",
    ).allMatches(data))
      match[2]!: match[1]!,
  };
  return {
    for (final path in files)
      path: named[path] ?? (path.startsWith('roboto/') ? 'Roboto' : path),
  };
}

String _key(String name) =>
    name.toLowerCase().replaceAll(RegExp('[^a-z0-9]'), '');

/// A family as `--only` names it: `old-turkic` for Noto Sans Old Turkic.
String _shortName(String family) => family
    .replaceFirst(RegExp('^Noto (Sans |Serif )?'), '')
    .toLowerCase()
    .replaceAll(' ', '-');

/// The languages the engine prefers some families for, as it says them itself; none where it does not.
Map<String, List<String>> _languages(Directory flutter) {
  final file = File('${_webEngine(flutter).path}/font_fallback_service.dart');
  if (!file.existsSync()) return const {};
  final table = RegExp(r'_kLanguageFontPreferences\b[^{]*\{([^}]*)\}')
      .firstMatch(file.readAsStringSync())?[1];
  return {
    for (final match in RegExp(
      r"'([A-Za-z-]+)':\s*<String>\[([^\]]*)\]",
    ).allMatches(table ?? ''))
      match[1]!: RegExp("'([^']+)'")
          .allMatches(match[2]!)
          .map((each) => each[1]!)
          .toList(),
  };
}

/// The files of [families] that [only] asks for. [roboto] goes with any of them: the engine asks for it on every page whose app
/// has none of its own.
List<String> _wanted(
  Map<String, String> families,
  Map<String, List<String>> languages,
  List<String> only, {
  required bool roboto,
}) {
  if (only.isEmpty) {
    return [
      for (final MapEntry(key: path, value: family) in families.entries)
        if (roboto || family != 'Roboto') path,
    ];
  }
  final names = <String, Set<String>>{};
  for (final family in families.values.toSet()) {
    for (final name in [
      family,
      _shortName(family),
      if (family == 'Noto Color Emoji') 'emoji',
    ]) {
      (names[_key(name)] ??= {}).add(family);
    }
  }
  final asked = {if (roboto) 'Roboto'};
  for (final name in only) {
    final tag = name.replaceAll('_', '-').toLowerCase();
    final preferred = [
      for (final MapEntry(key: language, value: each) in languages.entries)
        if (language.toLowerCase() == tag) ...each,
    ];
    final found = [
      ...?names[_key(name)],
      ...preferred.where(families.containsValue),
    ];
    // The face alone: it goes with any name, and no font of the engine's list is called so.
    if (found.isEmpty && _key(name) != 'monospace') {
      final scripts = families.values.toSet().map(_shortName).toList()..sort();
      throw _Fault(
        'The list has no fonts for $name.\n'
        'Scripts: ${scripts.join(', ')}, emoji, monospace.\n'
        'Languages: ${languages.keys.join(', ')}.',
      );
    }
    asked.addAll(found);
  }
  return [
    for (final MapEntry(key: path, value: family) in families.entries)
      if (asked.contains(family)) path,
  ];
}

String _size(int bytes) => bytes < 1000000
    ? '${(bytes / 1000).toStringAsFixed(1)} kB'
    : '${(bytes / 1000000).toStringAsFixed(1)} MB';

/// Does [each] for all of [items], eight at a time.
Future<void> _eight<T>(
  Iterable<T> items,
  Future<void> Function(T item) each,
) async {
  final left = items.iterator;
  Future<void> one() async {
    while (left.moveNext()) {
      await each(left.current);
    }
  }

  await Future.wait([for (var i = 0; i < 8; i++) one()]);
}

const _wait = Duration(seconds: 60);

/// Where the files come from, by their paths in the engine's list.
abstract interface class _Source {
  /// The size of [path], -1 where it is not said; throws where the file cannot be had.
  Future<int> size(String path);

  /// The bytes of [path], and how long the source says they are, -1 where it does not.
  Future<(Uint8List, int)> read(String path);

  void close();
}

class _Host implements _Source {
  _Host(this.address);

  final Uri address;

  final _client = HttpClient()
    ..autoUncompress = false
    ..connectionTimeout = const Duration(seconds: 30);

  Future<HttpClientResponse> _ask(String method, String path) async {
    final request = await _client
        .openUrl(method, address.resolve(path))
        .timeout(_wait);
    // The file's own bytes, so that its length is the one to check.
    request.headers.set(HttpHeaders.acceptEncodingHeader, 'identity');
    final response = await request.close().timeout(_wait);
    if (response.statusCode != 200) {
      await response.drain<void>().timeout(_wait);
      throw HttpException('the host answered ${response.statusCode}');
    }
    return response;
  }

  @override
  Future<int> size(String path) async {
    final response = await _ask('HEAD', path);
    await response.drain<void>().timeout(_wait);
    return response.contentLength;
  }

  @override
  Future<(Uint8List, int)> read(String path) async {
    final response = await _ask('GET', path);
    final read = BytesBuilder(copy: false);
    await response.timeout(_wait).forEach(read.add);
    return (read.takeBytes(), response.contentLength);
  }

  @override
  void close() => _client.close(force: true);
}

class _Folder implements _Source {
  _Folder(this.folder);

  final String folder;

  File _file(String path) {
    final file = File('$folder/$path');
    if (file.existsSync()) return file;
    throw const FileSystemException('not in the folder');
  }

  @override
  Future<int> size(String path) async => _file(path).lengthSync();

  @override
  Future<(Uint8List, int)> read(String path) async {
    final bytes = await _file(path).readAsBytes();
    return (bytes, bytes.length);
  }

  @override
  void close() {}
}

/// Why [bytes] are not the whole file at [path], or null. A woff2 says its own length.
String? _notWhole(String path, Uint8List bytes, int length) {
  if (length >= 0 && bytes.length != length) {
    return '${bytes.length} bytes of $length arrived';
  }
  if (!path.endsWith('.woff2')) return null;
  if (bytes.length < 12 || String.fromCharCodes(bytes, 0, 4) != 'wOF2') {
    return 'not a woff2 file';
  }
  final declared = ByteData.sublistView(bytes).getUint32(8);
  return declared == bytes.length
      ? null
      : '${bytes.length} bytes of the $declared it says it has';
}

/// Writes [target], which is there whole or not at all.
void _store(File target, List<int> bytes) {
  final part = File('${target.path}.part');
  part.parent.createSync(recursive: true);
  try {
    part.writeAsBytesSync(bytes);
    part.renameSync(target.path);
  } finally {
    if (part.existsSync()) part.deleteSync();
  }
}

/// Takes [path] from [source] to [target], which is left out if it is not whole, or not of the digest of the face it is
/// [pinned] to or of the one [listed].
Future<void> _take(
  _Source source,
  String path,
  File target,
  int length, {
  String? pinned,
  String? listed,
}) async {
  final (bytes, said) = await source.read(path);
  final fault =
      _notWhole(path, bytes, length >= 0 ? length : said) ??
      (pinned != null && _digest(bytes) != pinned
          ? 'not the SHA-256 of the face'
          : listed != null && _digest(bytes) != listed
          ? 'not the SHA-256 of the list'
          : null);
  if (fault != null) throw HttpException(fault);
  _store(target, bytes);
}

String _digest(List<int> bytes) => sha256.convert(bytes).toString();

/// A line as `sha256sum` writes it, in text or in binary mode.
final _line = RegExp(r'^([0-9a-fA-F]{64}) [ *](?:\./)?(.+)$');

/// The digest of each path [file] lists.
Map<String, String> _readDigests(File file) {
  final digests = <String, String>{};
  for (final (index, line) in file.readAsLinesSync().indexed) {
    if (line.trim().isEmpty) continue;
    final match = _line.firstMatch(line.trimRight());
    final where = '${file.path}, line ${index + 1}';
    if (match == null) throw _Fault('$where: not a line of sha256sum');
    final digest = match[1]!.toLowerCase();
    if ((digests[match[2]!] ??= digest) != digest) {
      throw _Fault('$where: ${match[2]} is above with another digest');
    }
  }
  return digests;
}

/// Writes [list] for the files of [paths], each where [placed] says, and says how it differs from [old].
void _writeDigests(
  File list,
  File Function(String path) placed,
  List<String> paths,
  Map<String, String> old,
  StringSink said,
) {
  final digests = {
    for (final path in [...paths]..sort())
      path: _digest(placed(path).readAsBytesSync()),
  };
  _store(
    list,
    utf8.encode(
      [
        for (final MapEntry(key: path, value: digest) in digests.entries)
          '$digest  $path\n',
      ].join(),
    ),
  );
  final added = digests.keys.where((path) => !old.containsKey(path)).length;
  final dropped = old.keys.where((path) => !digests.containsKey(path)).length;
  final changed = [
    for (final MapEntry(key: path, value: digest) in digests.entries)
      if (old[path] != null && old[path] != digest) path,
  ];
  said.writeln(
    'Wrote ${list.path}: ${digests.length} files, $added new, $dropped dropped.',
  );
  if (changed.isNotEmpty) {
    said.writeln('Other bytes under the same path than before:');
    changed.forEach(said.writeln);
  }
}

/// Writes the licence of [face] beside it, where a file of it is in [folder]: one of another face the app put there has a
/// licence of its own.
void _writeFaceLicence(Directory folder, MonoFace face) {
  final there = face.files.entries.any((each) {
    final file = File('${folder.path}/${each.key}');
    return file.existsSync() &&
        _digest(file.readAsBytesSync()) == each.value.sha256;
  });
  if (!there) return;
  File('${folder.path}/${face.name} font.txt')
      .writeAsStringSync('${face.holder}\n\n$_ofl');
}

/// Whether the page of [bootstrap], its `flutter_bootstrap.js`, asks for the face.
bool _asksForFace(File bootstrap) =>
    bootstrap.existsSync() &&
    RegExp(r'\bmonospace\s*:\s*true\b').hasMatch(
      bootstrap.readAsStringSync().replaceAll(
        RegExp(r'^\s*//.*$', multiLine: true),
        '',
      ),
    );

String _why(Object error) => switch (error) {
  HttpException(:final message) => message,
  SocketException(:final message) => message,
  FileSystemException(:final message) => message,
  _ => '$error',
};

/// Writes the licence of the fonts of [families] that are in [folder], beside them, for `dart run caney:notices`.
void _writeLicences(Directory folder, Map<String, String> families) {
  final there = {
    for (final MapEntry(key: path, value: family) in families.entries)
      if (File('${folder.path}/$path').existsSync()) family,
  };
  final cjk = RegExp(r'^Noto Sans (HK|JP|KR|SC|TC)$');
  final noto = there.where((family) => family.startsWith('Noto ')).toList();
  void write(String name, List<String> holders) =>
      File('${folder.path}/$name.txt')
          .writeAsStringSync('${holders.join('\n')}\n\n$_ofl');

  if (noto.isNotEmpty) {
    write('Noto fonts', [
      if (noto.any((each) => each != 'Noto Color Emoji' && !cjk.hasMatch(each))) 'Copyright 2022 The Noto Project Authors (https://github.com/notofonts)',
      if (noto.any(cjk.hasMatch)) "Copyright 2014-2021 Adobe (http://www.adobe.com/), with Reserved Font Name 'Source'",
      if (noto.contains('Noto Color Emoji'))
        'Copyright 2021 Google Inc. All Rights Reserved.',
    ]);
  }
  if (there.contains('Roboto')) {
    write('Roboto font', [
      'Copyright 2011 The Roboto Project Authors (https://github.com/googlefonts/roboto-classic)',
    ]);
  }
}

Future<int> runFonts(
  List<String> arguments, {
  Directory? app,
  StringSink? out,
  StringSink? err,
  MonoFace face = monoFace,
}) async {
  final said = out ?? stdout;
  final faults = err ?? stderr;
  String inApp(String path) =>
      File(path).isAbsolute ? path : '${(app ?? Directory.current).path}/$path';

  final _Request request;
  final Map<String, String> families;
  final List<String> wanted;
  final String into;
  final String faceInto;
  late final Directory folder;
  late final Directory faceFolder;
  final _Source source;
  // The source itself, or the face's own address where --from names no other.
  final _Source faceSource;
  final bool local;
  // The list of --digests; what a file has to match, nothing while the list is written anew; and what it said before that.
  File? list;
  Map<String, String>? digests;
  var old = <String, String>{};
  final there = <String>{};
  // Of the wanted: those the list does not name, and those there with other bytes than it says.
  var unlisted = <String>[];
  var other = <String>[];
  bool isFace(String path) => path.startsWith(_faceFolder);
  String nameOf(String path) => path.substring(_faceFolder.length);
  File target(String path) => File(
    isFace(path)
        ? '${faceFolder.path}/${nameOf(path)}'
        : '${folder.path}/$path',
  );
  try {
    request = _parse(arguments);
    final flutter = await _flutterRoot(request.flutter);
    families = _families(flutter);
    wanted = [
      ..._wanted(
        families,
        _languages(flutter),
        request.only,
        roboto: request.roboto,
      ),
      if (request.monospace)
        for (final name in face.files.keys) '$_faceFolder$name',
    ];
    into = '${request.to}/assets/fonts/fallback/';
    folder = Directory(inApp(into));
    faceInto = '${request.to}/assets/fonts/$_faceFolder';
    faceFolder = Directory(inApp(faceInto));
    there.addAll(wanted.where((path) => target(path).existsSync()));

    if (request.digests case final named?) {
      list = File(inApp(named));
      if (request.writeDigests) {
        if (list.existsSync()) old = _readDigests(list);
      } else if (!list.existsSync()) {
        throw _Fault('No file $named: --write-digests with --yes writes it.');
      } else {
        final listed = digests = _readDigests(list);
        unlisted = [
          for (final path in wanted)
            if (!listed.containsKey(path)) path,
        ];
        other = [
          for (final path in there)
            if (listed[path] != null &&
                _digest(target(path).readAsBytesSync()) != listed[path])
              path,
        ];
      }
    }

    local = !RegExp('^https?://', caseSensitive: false).hasMatch(request.from);
    if (local) {
      final from = inApp(request.from);
      if (!Directory(from).existsSync()) {
        throw _Fault('No folder ${request.from}');
      }
      source = _Folder(from);
    } else {
      final from = request.from;
      source = _Host(Uri.parse(from.endsWith('/') ? from : '$from/'));
    }
    faceSource = request.from == _host
        ? _Host(Uri.parse(face.address))
        : source;
  } on _Fault catch (fault) {
    faults.writeln(fault.message);
    return 2;
  } on FileSystemException catch (error) {
    faults.writeln('${error.message}: ${error.path}');
    return 2;
  }

  if (unlisted.isNotEmpty) {
    faults.writeln('Not listed in ${request.digests}:');
    unlisted.forEach(faults.writeln);
  }
  if (other.isNotEmpty) {
    faults.writeln(
      'There, but not as ${request.digests} says (remove them to take them again):',
    );
    other.forEach(faults.writeln);
  }
  final matches = unlisted.isEmpty && other.isEmpty;
  final missing = [
    for (final path in wanted)
      if (!there.contains(path) && !unlisted.contains(path)) path,
  ];
  final failed = <String>[];
  // Where a file is asked, and by what name.
  (_Source, String) asked(String path) => isFace(path) && faceSource != source
      ? (faceSource, face.files[nameOf(path)]!.name)
      : (source, path);
  final verb = local ? 'copy' : 'fetch';
  final fonts = missing.where((path) => !isFace(path)).toList();
  final ofFace = missing.where(isFace).toList();
  final allFonts = wanted.where((path) => !isFace(path)).length;
  try {
    if (missing.isNotEmpty) {
      // The sizes first: nothing is taken before they are said.
      final sizes = <String, int>{};
      final silent = <String, String>{};
      await _eight(missing, (path) async {
        try {
          final (from, name) = asked(path);
          sizes[path] = await from.size(name);
        } on Exception catch (error) {
          silent[path] = _why(error);
        }
      });
      String amount(List<String> paths) {
        final known = [
          for (final path in paths)
            if (sizes[path] case final size? when size >= 0) size,
        ];
        final unknown = paths.length - known.length;
        final without = local
            ? ' and $unknown it does not have'
            : ' and $unknown of a size the host did not say';
        return '${_size(known.fold(0, (a, b) => a + b))}${unknown == 0 ? '' : without}';
      }

      if (fonts.isNotEmpty) {
        said.writeln(
          '${fonts.length} font files to $verb, ${amount(fonts)}, from ${request.from}\n'
          'into $into (${allFonts - fonts.length} of $allFonts are there)',
        );
      }
      if (ofFace.isNotEmpty) {
        said.writeln(
          'The monospace face ${face.name}: ${ofFace.length} files to $verb, ${amount(ofFace)}, '
          'from ${faceSource == source ? request.from : face.address}\n'
          'into $faceInto (--no-monospace leaves it out)',
        );
      }
      if (local) {
        // With --yes they are named below, as not copied.
        if (silent.isNotEmpty && !request.yes) {
          faults.writeln('Not in ${request.from}:');
          (silent.keys.toList()..sort()).forEach(faults.writeln);
        }
      } else if (silent.entries.firstOrNull case final first?) {
        faults.writeln('No size for ${first.key}: ${first.value}');
      }
      if (request.yes) {
        await _eight(missing, (path) async {
          try {
            final (from, name) = asked(path);
            await _take(
              from,
              name,
              target(path),
              sizes[path] ?? -1,
              pinned: isFace(path) ? face.files[nameOf(path)]!.sha256 : null,
              listed: digests?[path],
            );
          } on Exception catch (error) {
            failed.add('$path: ${_why(error)}');
          }
        });
        said.writeln(
          '${local ? 'Copied' : 'Fetched'} ${missing.length - failed.length} files.',
        );
      }
    }
    if (matches) {
      if (fonts.isEmpty && allFonts > 0) {
        said.writeln('All $allFonts font files are in $into.');
      }
      if (ofFace.isEmpty && request.monospace) {
        said.writeln('The monospace face is in $faceInto.');
      }
    }
    if (request.monospace &&
        !_asksForFace(File(inApp('${request.to}/flutter_bootstrap.js')))) {
      said.writeln(
        'A page takes the monospace face where ${request.to}/flutter_bootstrap.js says '
        'caneyStart({ monospace: true }).',
      );
    }

    if (!request.yes) {
      if (missing.isNotEmpty) {
        said.writeln(
          'Nothing was ${local ? 'copied' : 'fetched'}: run this again with --yes.',
        );
      }
      if (request.writeDigests) {
        said.writeln(
          '${request.digests} was not written: run this again with --yes.',
        );
      }
      return missing.isEmpty && matches && !request.writeDigests ? 0 : 1;
    }

    _writeLicences(folder, families);
    if (request.monospace) _writeFaceLicence(faceFolder, face);
    if (failed.isNotEmpty) {
      faults.writeln('Not ${local ? 'copied' : 'fetched'}:');
      (failed..sort()).forEach(faults.writeln);
    }
    if (request.writeDigests) {
      if (failed.isEmpty) {
        _writeDigests(list!, target, wanted, old, said);
      } else {
        said.writeln(
          '${request.digests} was not written: not every file was taken.',
        );
      }
    }
    return failed.isEmpty && matches ? 0 : 1;
  } on FileSystemException catch (error) {
    faults.writeln('${error.message}: ${error.path}');
    return 1;
  } finally {
    source.close();
    if (faceSource != source) faceSource.close();
  }
}

Future<void> main(List<String> arguments) async {
  exitCode = await runFonts(arguments);
}

// The SIL Open Font License 1.1, under which the Noto fonts and Roboto are given.
const _ofl = '''
This Font Software is licensed under the SIL Open Font License, Version 1.1.
This license is copied below, and is also available with a FAQ at:
https://scripts.sil.org/OFL


-----------------------------------------------------------
SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007
-----------------------------------------------------------

PREAMBLE
The goals of the Open Font License (OFL) are to stimulate worldwide
development of collaborative font projects, to support the font creation
efforts of academic and linguistic communities, and to provide a free and
open framework in which fonts may be shared and improved in partnership
with others.

The OFL allows the licensed fonts to be used, studied, modified and
redistributed freely as long as they are not sold by themselves. The
fonts, including any derivative works, can be bundled, embedded,
redistributed and/or sold with any software provided that any reserved
names are not used by derivative works. The fonts and derivatives,
however, cannot be released under any other type of license. The
requirement for fonts to remain under this license does not apply
to any document created using the fonts or their derivatives.

DEFINITIONS
"Font Software" refers to the set of files released by the Copyright
Holder(s) under this license and clearly marked as such. This may
include source files, build scripts and documentation.

"Reserved Font Name" refers to any names specified as such after the
copyright statement(s).

"Original Version" refers to the collection of Font Software components as
distributed by the Copyright Holder(s).

"Modified Version" refers to any derivative made by adding to, deleting,
or substituting -- in part or in whole -- any of the components of the
Original Version, by changing formats or by porting the Font Software to a
new environment.

"Author" refers to any designer, engineer, programmer, technical
writer or other person who contributed to the Font Software.

PERMISSION & CONDITIONS
Permission is hereby granted, free of charge, to any person obtaining
a copy of the Font Software, to use, study, copy, merge, embed, modify,
redistribute, and sell modified and unmodified copies of the Font
Software, subject to the following conditions:

1) Neither the Font Software nor any of its individual components,
in Original or Modified Versions, may be sold by itself.

2) Original or Modified Versions of the Font Software may be bundled,
redistributed and/or sold with any software, provided that each copy
contains the above copyright notice and this license. These can be
included either as stand-alone text files, human-readable headers or
in the appropriate machine-readable metadata fields within text or
binary files as long as those fields can be easily viewed by the user.

3) No Modified Version of the Font Software may use the Reserved Font
Name(s) unless explicit written permission is granted by the corresponding
Copyright Holder. This restriction only applies to the primary font name as
presented to the users.

4) The name(s) of the Copyright Holder(s) or the Author(s) of the Font
Software shall not be used to promote, endorse or advertise any
Modified Version, except to acknowledge the contribution(s) of the
Copyright Holder(s) and the Author(s) or with their explicit written
permission.

5) The Font Software, modified or unmodified, in part or in whole,
must be distributed entirely under this license, and must not be
distributed under any other license. The requirement for fonts to
remain under this license does not apply to any document created
using the Font Software.

TERMINATION
This license becomes null and void if any of the above conditions are
not met.

DISCLAIMER
THE FONT SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT
OF COPYRIGHT, PATENT, TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL THE
COPYRIGHT HOLDER BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM
OTHER DEALINGS IN THE FONT SOFTWARE.
''';
