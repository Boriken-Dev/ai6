// Writes the licences of what an app carries beside its Dart packages: the crates its Rust core links, and the texts the app keeps
// for its other native parts. `package:caney/licenses.dart` gives the file to Flutter's licence page.
//
//   dart run caney:notices --manifest rust/Cargo.toml [--target <triple>]... [--texts <folder>]... [--check]
//
// The file is as Flutter writes its own NOTICES: entries with a line of 80 dashes between them, each the names, an empty line and
// the text.
import 'dart:convert';
import 'dart:io';

import '../tool/web/standard_licences.dart';

const _usage = '''
Usage: dart run caney:notices [options]

  --manifest FILE   the Cargo.toml of the app's Rust core; its Cargo.lock is read, not changed
  --package NAME    in a workspace, the crate that is linked into the app (repeat for several)
  --target TRIPLE   a platform the app is built for (repeat for several; default: every platform)
  --features LIST   the features the app builds its core with; --no-default-features too
  --prefer LIST     which licence of a crate that offers neither MIT nor Apache-2.0
  --texts FOLDER    a folder of texts, one part a file, named for the part (repeat for several). A file named for a crate is that
                    crate's text
  --to FILE         what is written (default: assets/native_notices.txt)
  --check           writes nothing, and says whether the file is current (exit code 1 where it is not)''';

typedef _Crate = ({
  String name,
  String version,
  String folder,
  String? source,
  String? license,
  String? licenseFile,
  List<String> authors,
  String? repository,
});

/// A fault to say, and the exit code it ends with.
class _Fault implements Exception {
  _Fault(this.message, [this.code = 2]);

  final String message;
  final int code;
}

class _Request {
  String? manifest;
  String to = 'assets/native_notices.txt';
  bool check = false;
  bool noDefaultFeatures = false;
  final packages = <String>[];
  final targets = <String>[];
  final features = <String>[];
  final prefer = <String>[];
  final texts = <String>[];
}

_Request _parse(List<String> arguments) {
  final request = _Request();
  for (var i = 0; i < arguments.length; i++) {
    final argument = arguments[i];
    String value() => i + 1 < arguments.length
        ? arguments[++i]
        : throw _Fault('Missing value after $argument\n$_usage');
    switch (argument) {
      case '--manifest':
        request.manifest = value();
      case '--package':
        request.packages.add(value());
      case '--target':
        request.targets.add(value());
      case '--features':
        request.features.add(value());
      case '--no-default-features':
        request.noDefaultFeatures = true;
      case '--prefer':
        request.prefer.addAll(value().split(',').map((each) => each.trim()));
      case '--texts':
        request.texts.add(value());
      case '--to':
        request.to = value();
      case '--check':
        request.check = true;
      default:
        throw _Fault('Unknown argument $argument\n$_usage');
    }
  }
  if (request.manifest == null && request.texts.isEmpty) {
    throw _Fault('Nothing to write from: give --manifest or --texts.\n$_usage');
  }
  return request;
}

String _in(Directory app, String path) =>
    File(path).isAbsolute ? path : '${app.path}/$path';

Future<Map<String, Object?>> _metadata(
  _Request request,
  Directory app,
  String? target,
  Map<String, String>? environment,
) async {
  final cargo =
      environment?['CARGO'] ?? Platform.environment['CARGO'] ?? 'cargo';
  final ProcessResult result;
  try {
    result = await Process.run(
      cargo,
      [
        'metadata',
        '--format-version',
        '1',
        '--locked',
        '--manifest-path',
        _in(app, request.manifest!),
        if (target != null) ...['--filter-platform', target],
        for (final each in request.features) ...['--features', each],
        if (request.noDefaultFeatures) '--no-default-features',
      ],
      environment: environment,
      stdoutEncoding: utf8,
      stderrEncoding: utf8,
    );
  } on ProcessException catch (error) {
    throw _Fault('$cargo could not be run: ${error.message}');
  }
  if (result.exitCode != 0) {
    throw _Fault('cargo metadata failed:\n${result.stderr}');
  }
  return jsonDecode(result.stdout as String) as Map<String, Object?>;
}

List<Map<String, Object?>> _objects(Object? list) =>
    (list! as List<Object?>).cast<Map<String, Object?>>();

/// Adds to [linked] the crates of [metadata] that end up in what the roots build: their normal dependencies, without proc macros,
/// which run in the compiler, and without the app's own crates, which are still followed.
void _addLinked(
  Map<String, Object?> metadata,
  List<String> roots,
  Map<String, _Crate> linked,
) {
  final packages = {
    for (final each in _objects(metadata['packages'])) each['id']!: each,
  };
  final resolve = metadata['resolve']! as Map<String, Object?>;
  final nodes = {
    for (final each in _objects(resolve['nodes'])) each['id']!: each,
  };
  final queue = <Object>[];
  if (roots.isEmpty) {
    queue.add(
      resolve['root'] ??
          (throw _Fault(
            'This manifest is a workspace: say what is linked into the app with --package.',
          )),
    );
  } else {
    final members = {
      for (final id in metadata['workspace_members']! as List<Object?>)
        packages[id]!['name']: id!,
    };
    for (final name in roots) {
      queue.add(
        members[name] ??
            (throw _Fault(
              'No crate $name in this workspace; it has ${members.keys.join(', ')}.',
            )),
      );
    }
  }
  final seen = <Object>{};
  while (queue.isNotEmpty) {
    final id = queue.removeLast();
    if (!seen.add(id)) continue;
    final package = packages[id]!;
    final macro = _objects(package['targets']).any(
      (target) => (target['kind']! as List<Object?>).contains('proc-macro'),
    );
    if (macro) continue;
    final publish = package['publish'] as List<Object?>?;
    final own = package['source'] == null && publish != null && publish.isEmpty;
    if (!own) {
      linked[id as String] = (
        name: package['name']! as String,
        version: package['version']! as String,
        folder: File(package['manifest_path']! as String).parent.path,
        source: package['source'] as String?,
        license: package['license'] as String?,
        licenseFile: package['license_file'] as String?,
        authors: (package['authors']! as List<Object?>).cast<String>(),
        repository: package['repository'] as String?,
      );
    }
    for (final dependency in _objects(nodes[id]!['deps'])) {
      final normal = _objects(dependency['dep_kinds'])
          .any((kind) => kind['kind'] == null);
      if (normal) queue.add(dependency['pkg']!);
    }
  }
}

String _fileName(String path) => path.split(RegExp(r'[/\\]')).last;

/// [entities] in an order that is the same on every system.
List<T> _sorted<T extends FileSystemEntity>(Iterable<T> entities) =>
    entities.toList()
      ..sort((a, b) => _fileName(a.path).compareTo(_fileName(b.path)));

/// A text with LF ends, no trailing blanks, and no line that would end an entry.
String _clean(String text) {
  final lines = const LineSplitter()
      .convert(text)
      .map((line) => line.trimRight())
      .map((line) => line == '-' * 80 ? '-' * 79 : line)
      .toList();
  final first = lines.indexWhere((line) => line.isNotEmpty);
  if (first < 0) return '';
  return lines
      .sublist(first, lines.lastIndexWhere((line) => line.isNotEmpty) + 1)
      .join('\n');
}

/// The text of a crate's [file]. A link in a git checkout can be a file that holds the path it points at.
String _textOf(File file) {
  var current = file;
  var text = '';
  for (var depth = 0; depth < 4; depth++) {
    text = utf8.decode(current.readAsBytesSync(), allowMalformed: true);
    final path = text.trim();
    if (!path.startsWith('..') || path.contains('\n')) break;
    final next = File('${current.parent.path}/$path');
    if (!next.existsSync()) break;
    current = next;
  }
  return _clean(text);
}

const _words = [
  'agpl',
  'apache',
  'bsd',
  'bsl',
  'cc0',
  'gpl',
  'isc',
  'lgpl',
  'mit',
  'mpl',
  'openssl',
  'unicode',
  'unlicense',
  'zlib',
];

/// The word a file of the licence [id] has in its name.
String _wordOf(String id) {
  final lower = id.toLowerCase();
  if (lower == '0bsd') return 'bsd';
  return _words.where(lower.startsWith).firstOrNull ?? lower.split('-').first;
}

/// The licences [expression] offers, each the set that has to be shown together. A [FormatException] where it is not an
/// expression of SPDX, or the older `A/B`.
List<Set<String>> _alternatives(String expression) {
  final tokens = RegExp(r'\(|\)|/|[^\s()/]+')
      .allMatches(expression)
      .map((match) => match[0]!)
      .toList();
  var at = 0;
  String? peek() => at < tokens.length ? tokens[at] : null;
  Never bad() => throw FormatException('Not a licence expression', expression);

  late List<Set<String>> Function() either;
  List<Set<String>> one() {
    final token = peek() ?? bad();
    at++;
    if (token == '(') {
      final inside = either();
      if (peek() != ')') bad();
      at++;
      return inside;
    }
    if (const [')', '/', 'AND', 'OR', 'WITH'].contains(token)) bad();
    if (peek() != 'WITH') {
      return [
        {token},
      ];
    }
    at++;
    final exception = peek() ?? bad();
    at++;
    return [
      {'$token WITH $exception'},
    ];
  }

  List<Set<String>> both() {
    var all = one();
    while (peek() == 'AND') {
      at++;
      final next = one();
      all = [
        for (final left in all)
          for (final right in next) {...left, ...right},
      ];
    }
    return all;
  }

  either = () {
    final all = both();
    while (peek() == 'OR' || peek() == '/') {
      at++;
      all.addAll(both());
    }
    return all;
  };

  final result = either();
  if (at != tokens.length) bad();
  return result;
}

/// The word of [_words] that [token] of a file's name stands for, if any: `gplv2`, `apache2`, `boost`, and `a2` for Apache-2.0.
String? _wordIn(String token) {
  final name = token.replaceFirst(RegExp('^licen[cs]e'), '');
  if (_words.contains(name)) return name;
  if (name == 'boost') return 'bsl';
  // The WHATWG's text is BSD-3-Clause; encoding_rs names its file so.
  if (name == 'whatwg') return 'bsd';
  if (name == 'a2' || name == 'a2llvm') return 'apache';
  final unversioned = name.replaceFirst(RegExp(r'v?\d+$'), '');
  return _words.contains(unversioned) ? unversioned : null;
}

/// The licence files of a folder, by what their names say they are.
class _Files {
  _Files._();

  /// Those of [folder], and the file [named] there by a manifest.
  _Files(String folder, {String? named}) {
    final found = <String, File>{};
    for (final entity in _sorted(Directory(folder).listSync())) {
      final name = _fileName(entity.path);
      if (entity is File && _isLicenceName(name)) found[name] = entity;
      // The layout of REUSE: a folder of texts named for their licences.
      if (entity is Directory &&
          RegExp(r'^\.?licen[cs]es?$', caseSensitive: false).hasMatch(name)) {
        for (final file in _sorted(entity.listSync().whereType<File>())) {
          found['$name/${_fileName(file.path)}'] = file;
        }
      }
    }
    // What the manifest names counts whatever it is called, and wherever it is.
    final declared = named == null ? null : File('$folder/$named');
    if (declared != null && declared.existsSync()) {
      final name = _fileName(declared.path);
      found.putIfAbsent(name, () => declared);
    }
    for (final MapEntry(key: path, value: file) in found.entries) {
      final text = _textOf(file);
      if (text.isEmpty) continue;
      final tokens = _tokens(_fileName(path));
      final word = tokens.map(_wordIn).nonNulls.firstOrNull;
      if (tokens.first.startsWith('notice') || tokens.first == 'copyright') {
        always.add(text);
      } else if (word != null) {
        (specific[word] ??= []).add(text);
      } else if ((tokens.length == 1 &&
              const [
                'copying',
                'licence',
                'license',
              ].contains(tokens.single)) ||
          (declared != null && declared.path == file.path)) {
        generic.add(text);
      } else {
        // Such as the licence of a part taken from elsewhere.
        always.add(text);
      }
    }
  }

  final specific = <String, List<String>>{};
  final generic = <String>[];
  final always = <String>[];

  /// Whether no file here is of a licence itself: notices and the licences of parts aside.
  bool get none => specific.isEmpty && generic.isEmpty;

  /// These, filled up with what [above] has and these lack.
  _Files under(_Files above) => _Files._()
    ..specific.addAll({...above.specific, ...specific})
    ..generic.addAll(generic.isEmpty ? above.generic : generic)
    ..always.addAll([...always, ...above.always]);

  static List<String> _tokens(String name) => name
      .toLowerCase()
      .replaceFirst(RegExp(r'\.(txt|md|markdown|rst|html)$'), '')
      .split(RegExp(r'[-_. ]+'))
      .where((token) => token.isNotEmpty)
      .toList();

  static bool _isLicenceName(String name) =>
      !RegExp(r'\.(rs|toml|json|ya?ml|py|sh|lock)$').hasMatch(name) &&
      _tokens(name).any(
        (token) =>
            RegExp('^(licen[cs]e|copying|copyright|unlicense)|notice')
                .hasMatch(token),
      );
}

/// The folders above [crate] whose licence files cover it, the nearest first: up to the root of the checkout of one from git, of
/// the workspace of one from a path. None for one from a registry, or where there is no such root.
List<String> _above(_Crate crate) {
  final git = crate.source?.startsWith('git+') ?? false;
  if (!git && crate.source != null) return const [];
  bool isRoot(String folder) {
    // cargo's mark on a checkout it made; a vendored crate has none above it.
    if (git) return File('$folder/.cargo-ok').existsSync();
    final manifest = File('$folder/Cargo.toml');
    return manifest.existsSync() &&
        RegExp(r'^\s*\[\s*workspace\s*[\].]', multiLine: true).hasMatch(
          utf8.decode(manifest.readAsBytesSync(), allowMalformed: true),
        );
  }

  final above = <String>[];
  var folder = Directory(crate.folder);
  while (!isRoot(folder.path)) {
    // A workspace is not looked for outside the crate's repository.
    if (!git &&
        FileSystemEntity.typeSync('${folder.path}/.git') !=
            FileSystemEntityType.notFound) {
      return const [];
    }
    if (folder.parent.path == folder.path) return const [];
    folder = folder.parent;
    above.add(folder.path);
  }
  return above;
}

/// The place of the set [ids] in [preference]: of the first of them it names.
int _rank(Set<String> ids, List<String> preference) =>
    ids.fold(preference.length, (best, id) {
      final base = id.split(' WITH ').first.toLowerCase();
      final at = preference.indexWhere((each) => each.toLowerCase() == base);
      return at >= 0 && at < best ? at : best;
    });

/// [offered] by rank, and as written where the rank is the same: List.sort keeps no order.
List<Set<String>> _ordered(
  List<Set<String>> offered,
  List<String> preference,
) => [
  for (var at = 0; at <= preference.length; at++)
    ...offered.where((ids) => _rank(ids, preference) == at),
];

/// The texts of [files] to show for what is [offered], with the licences chosen, or that the app has to choose.
({List<String> texts, Set<String>? chosen, bool choose}) _pick(
  _Files files,
  List<Set<String>>? offered,
  List<String> preference,
) {
  if (offered == null) {
    return (
      texts: [
        ...files.specific.values.expand((each) => each),
        ...files.generic,
        ...files.always,
      ],
      chosen: null,
      choose: false,
    );
  }
  final ordered = _ordered(offered, preference);
  final complete = ordered
      .where((ids) => ids.every((id) => files.specific[_wordOf(id)] != null))
      .toList();
  final usable = complete.isNotEmpty
      ? complete
      : (files.generic.isEmpty ? const <Set<String>>[] : ordered);
  if (usable.isEmpty) return (texts: const [], chosen: null, choose: false);
  final chosen = usable.first;
  if (usable.length > 1 && _rank(chosen, preference) == preference.length) {
    return (texts: const [], chosen: null, choose: true);
  }
  final named = offered.expand((ids) => ids).map(_wordOf).toSet();
  return (
    texts: [
      for (final id in chosen) ...?files.specific[_wordOf(id)],
      if (chosen.any((id) => files.specific[_wordOf(id)] == null))
        ...files.generic,
      for (final MapEntry(key: word, value: texts) in files.specific.entries)
        if (!named.contains(word)) ...texts,
      ...files.always,
    ],
    chosen: chosen,
    choose: false,
  );
}

final _standard = {
  for (final MapEntry(key: id, value: text) in standardLicences.entries)
    id.toLowerCase(): _clean(text),
};

/// The licences of [offered] whose standard texts serve for [crate], or null where none do.
Set<String>? _byStandardText(
  _Crate crate,
  List<Set<String>> offered,
  List<String> prefer,
) {
  final usable = offered.where(
    (ids) => ids.every((id) {
      final lower = id.toLowerCase();
      // The MPL asks to be told where the source is.
      return _standard.containsKey(lower) &&
          (lower != 'mpl-2.0' || crate.repository != null);
    }),
  );
  return _ordered(usable.toList(), [
    'Apache-2.0',
    'MIT',
    ...prefer,
    ...standardLicences.keys,
  ]).firstOrNull;
}

/// What is known of a crate that brings no licence file, on one line.
String _known(_Crate crate) => [
  '${crate.name} ${crate.version} comes without a licence file. Its Cargo.toml says: licence ${crate.license}',
  if (crate.authors.isNotEmpty) 'authors ${crate.authors.join(', ')}',
  if (crate.repository != null) 'repository ${crate.repository}',
].join('; ').replaceAll(RegExp(r'\s+'), ' ');

enum _Origin { own, above, standard }

/// The texts to show for a crate, where they came from, and under which licences.
typedef _Found = ({
  List<String> texts,
  List<String> standard,
  _Origin origin,
  Set<String>? chosen,
  bool choose,
});

List<Set<String>>? _offered(_Crate crate) {
  try {
    return crate.license == null ? null : _alternatives(crate.license!);
  } on FormatException {
    // An older crate's own words: every text it has is shown.
    return null;
  }
}

/// The texts of [crate], none where there are none to give.
_Found _textsFor(_Crate crate, List<String> prefer) {
  final own = _Files(crate.folder, named: crate.licenseFile);
  final offered = _offered(crate);
  final preference = ['MIT', 'Apache-2.0', ...prefer];
  _Found found(
    ({List<String> texts, Set<String>? chosen, bool choose}) picked,
    _Origin origin,
  ) => (
    texts: picked.texts,
    standard: const [],
    origin: origin,
    chosen: picked.chosen,
    choose: picked.choose,
  );

  var result = found(_pick(own, offered, preference), _Origin.own);
  if (result.choose || !own.none && result.texts.isNotEmpty) return result;
  for (final folder in _above(crate)) {
    final files = _Files(folder);
    if (files.none) continue;
    return found(_pick(own.under(files), offered, preference), _Origin.above);
  }
  final registry = crate.source != null && !crate.source!.startsWith('git+');
  if (!registry || !own.none || offered == null) return result;
  final ids = _byStandardText(crate, offered, prefer);
  if (ids == null) return result;
  return (
    texts: own.always,
    standard: [for (final id in ids) _standard[id.toLowerCase()]!],
    origin: _Origin.standard,
    chosen: ids,
    choose: false,
  );
}

bool _isGpl(String id) =>
    RegExp('^[al]?gpl', caseSensitive: false).hasMatch(id);

/// Whether what is shown for [crate] is under the GPL family: the licences [chosen] for its texts, or with none chosen, that it
/// offers nothing else.
bool _underGpl(_Crate crate, Set<String>? chosen) {
  if (chosen != null) return chosen.any(_isGpl);
  final offered = _offered(crate);
  return offered == null
      ? (crate.license ?? '').toLowerCase().contains('gpl')
      : offered.every((ids) => ids.any(_isGpl));
}

bool _isFont(String name) =>
    RegExp(r'\.(ttf|otf|ttc|woff2?)$', caseSensitive: false).hasMatch(name);

/// The parts of [folders], by their names.
Map<String, List<String>> _given(List<String> folders, Directory app) {
  final parts = <String, List<String>>{};
  for (final path in folders) {
    final folder = Directory(_in(app, path));
    if (!folder.existsSync()) throw _Fault('No folder $path');
    for (final file in _sorted(folder.listSync().whereType<File>())) {
      final name = _fileName(file.path);
      // A font lies beside its licence where `caney:fonts` puts one.
      if (name.startsWith('.') || _isFont(name)) continue;
      final String text;
      try {
        text = _clean(utf8.decode(file.readAsBytesSync()));
      } on FormatException {
        throw _Fault('$path/$name is not a text in UTF-8', 1);
      }
      if (text.isEmpty) continue;
      (parts[name.replaceFirst(RegExp(r'\.(txt|md)$'), '')] ??= []).add(text);
    }
  }
  return parts;
}

int _byName(String a, String b) {
  final lower = a.toLowerCase().compareTo(b.toLowerCase());
  return lower != 0 ? lower : a.compareTo(b);
}

/// The file: each text of [parts] once, with the names it is for, and before it the lines [known] has for it.
String _write(Map<String, List<String>> parts, Map<String, Set<String>> known) {
  final names = <String, Set<String>>{};
  for (final MapEntry(key: name, value: texts) in parts.entries) {
    for (final text in texts) {
      (names[text] ??= {}).add(name);
    }
  }
  final entries = [
    for (final MapEntry(key: text, value: each) in names.entries)
      [
        (each.toList()..sort(_byName)).join('\n'),
        if (known[text] case final lines?)
          (lines.toList()..sort(_byName)).join('\n'),
        text,
      ].join('\n\n'),
  ]..sort(_byName);
  return entries.isEmpty ? '' : '${entries.join('\n${'-' * 80}\n')}\n';
}

/// The file, and what there is to say of it.
Future<({String text, List<String> summary})> _notices(
  _Request request,
  Directory app,
  Map<String, String>? environment,
) async {
  final given = _given(request.texts, app);
  final linked = <String, _Crate>{};
  if (request.manifest != null) {
    for (final target in request.targets.isEmpty ? [null] : request.targets) {
      _addLinked(
        await _metadata(request, app, target, environment),
        request.packages,
        linked,
      );
    }
  }
  final crates = linked.values.toList()
    ..sort(
      (a, b) => _byName('${a.name} ${a.version}', '${b.name} ${b.version}'),
    );
  final parts = <String, List<String>>{};
  final known = <String, Set<String>>{};
  final from = {for (final origin in _Origin.values) origin: 0};
  final gpl = <String>[];
  final missing = <String>[];
  final choices = <String>[];
  for (final crate in crates) {
    void underGpl(Set<String>? chosen) {
      if (_underGpl(crate, chosen)) {
        gpl.add(
          'GPL family: ${crate.name} ${crate.version} (${crate.license})',
        );
      }
    }

    if (given.containsKey(crate.name)) {
      underGpl(null);
      continue;
    }
    final found = _textsFor(crate, request.prefer);
    if (found.choose) {
      choices.add('  ${crate.name} ${crate.version} offers "${crate.license}"');
    } else if (found.texts.isEmpty && found.standard.isEmpty) {
      missing.add(
        '  ${crate.name} ${crate.version} (${crate.license ?? 'no licence declared'}) in ${crate.folder}',
      );
    } else {
      (parts[crate.name] ??= []).addAll([...found.standard, ...found.texts]);
      for (final text in found.standard) {
        (known[text] ??= {}).add(_known(crate));
      }
      from[found.origin] = from[found.origin]! + 1;
      underGpl(found.chosen);
    }
  }
  if (missing.isNotEmpty || choices.isNotEmpty) {
    throw _Fault(
      [
        if (choices.isNotEmpty) ...[
          'A licence to choose, with --prefer:',
          ...choices,
        ],
        if (missing.isNotEmpty) ...[
          'No licence text found for:',
          ...missing,
          'Give each as <a --texts folder>/<crate>.txt. A crate of your own, with publish = false in its Cargo.toml, is left out.',
        ],
      ].join('\n'),
      1,
    );
  }
  for (final MapEntry(key: name, value: texts) in given.entries) {
    (parts[name] ??= []).addAll(texts);
  }
  return (
    text: _write(parts, known),
    summary: [
      ...gpl,
      'Crates with their own text: ${from[_Origin.own]}',
      'Crates with the text from above them: ${from[_Origin.above]}',
      'Crates with a standard text: ${from[_Origin.standard]}',
      'Texts from the app: ${given.length}',
    ],
  );
}

/// [environment] is added to what `cargo` is run with.
Future<int> runNotices(
  List<String> arguments, {
  Directory? app,
  Map<String, String>? environment,
  StringSink? out,
  StringSink? err,
}) async {
  final folder = app ?? Directory.current;
  final said = out ?? stdout;
  final faults = err ?? stderr;
  try {
    final request = _parse(arguments);
    final (:text, :summary) = await _notices(request, folder, environment);
    final file = File(_in(folder, request.to));
    var code = 0;
    if (!request.check) {
      final bytes = utf8.encode(text);
      file.parent.createSync(recursive: true);
      file.writeAsBytesSync(bytes);
      said.writeln('Wrote ${request.to}: ${bytes.length} bytes.');
    } else if (file.existsSync() &&
        utf8
                .decode(file.readAsBytesSync(), allowMalformed: true)
                .replaceAll('\r\n', '\n') ==
            text) {
      said.writeln('${request.to} is current.');
    } else {
      faults.writeln(
        '${request.to} is not current: run this again without --check.',
      );
      code = 1;
    }
    summary.forEach(said.writeln);
    return code;
  } on _Fault catch (fault) {
    faults.writeln(fault.message);
    return fault.code;
  } on FileSystemException catch (error) {
    faults.writeln('${error.message}: ${error.path}');
    return 2;
  }
}

Future<void> main(List<String> arguments) async {
  exitCode = await runNotices(arguments);
}
