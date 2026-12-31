// Makes a new app on caney: `flutter create`, and then the app of `tool/new_app` in place of the counter.
//
//   dart run "caney@{git: https://github.com/Boriken-Dev/caney.git}" create my_app     with nothing but Flutter
//   dart run caney:create ../my_app                                                    in an app that has caney
import 'dart:convert';
import 'dart:io';
import 'dart:isolate';

import 'runner.dart' show changeRunners;
import 'web.dart' show copyWebFiles;

const _git = 'https://github.com/Boriken-Dev/caney.git';

// The commit of guatiao an app made with --forms depends on.
const _guatiao = '0f8ef9acf2ef1baa42c2e353cda02d13a5797597';

String _guatiaoPackage(String name) =>
    '''
  $name:
    git:
      url: https://github.com/Boriken-Dev/guatiao.git
      path: bindings/dart/$name
      ref: $_guatiao
''';

const _usage = '''
Usage: create <folder> [options]

  --name NAME        the package, in lower_case (default: the folder's name)
  --org ORG          the organisation in the app's identifiers (default: com.example)
  --platforms LIST   default: web,windows,macos,linux (android and ios are the others)
  --forms            the settings drawn from a schema, by guatiao: building the app needs Rust, and it has no web
  --ref COMMIT       the commit of caney (default: the one this command is of)
  --caney FOLDER     caney from a folder on this computer in place of its repository''';

/// What a run was asked for, or what is wrong with it.
typedef CreateRequest = ({
  String folder,
  String name,
  String org,
  String platforms,
  bool forms,
  String? ref,
  String? caney,
});

/// Reads [arguments]; a [FormatException] says what is wrong with them.
CreateRequest parseCreate(List<String> arguments) {
  final options = <String, String>{};
  String? folder;
  var forms = false;
  for (var i = 0; i < arguments.length; i++) {
    final each = arguments[i];
    if (each == '--forms') {
      forms = true;
      continue;
    }
    if (!each.startsWith('-')) {
      if (folder != null) throw FormatException('One folder, not also $each.');
      folder = each;
      continue;
    }
    final cut = each.indexOf('=');
    final option = cut < 0 ? each : each.substring(0, cut);
    if (!const {
      '--name',
      '--org',
      '--platforms',
      '--ref',
      '--caney',
    }.contains(option)) {
      throw FormatException('There is no option $option.');
    }
    if (cut < 0 && i + 1 == arguments.length) {
      throw FormatException('$option needs a value.');
    }
    options[option] = cut < 0 ? arguments[++i] : each.substring(cut + 1);
  }
  if (folder == null) throw const FormatException('Name a folder.');
  final last = Directory(folder).absolute.uri
      .normalizePath()
      .pathSegments
      .where((part) => part.isNotEmpty)
      .last;
  final name =
      options['--name'] ??
      last.toLowerCase().replaceAll(RegExp('[^a-z0-9_]+'), '_');
  if (!RegExp(r'^[a-z][a-z0-9_]*$').hasMatch(name)) {
    throw FormatException(
      '"$name" cannot be the name of a package: letters, digits and _, a letter first. Give one with --name.',
    );
  }
  final platforms =
      options['--platforms'] ??
      (forms ? 'windows,macos,linux' : 'web,windows,macos,linux');
  if (forms && platforms.split(',').contains('web')) {
    throw const FormatException(
      '--forms has no web: a page needs a WebAssembly module of guatiao, which an app has to build itself.',
    );
  }
  return (
    folder: folder,
    name: name,
    org: options['--org'] ?? 'com.example',
    platforms: platforms,
    forms: forms,
    ref: options['--ref'],
    caney: options['--caney'],
  );
}

/// `my_app` as the words a person reads: `My app`.
String titleOf(String name) {
  final words = name.split('_').where((word) => word.isNotEmpty).join(' ');
  return words[0].toUpperCase() + words.substring(1);
}

/// The commit in the path of a build of a git package: pub's cache has it after the name, `dart run` and `dart install` as a folder.
String? commitIn(String path) =>
    RegExp(r'[/\\-]([0-9a-f]{40})(?=[/\\])').firstMatch(path)?.group(1);

/// Whether cargo is where guatiao's build looks for it: on the PATH, or where rustup puts it.
bool hasCargo(Map<String, String> environment) {
  final home = environment['HOME'] ?? environment['USERPROFILE'];
  final name = Platform.isWindows ? 'cargo.exe' : 'cargo';
  return [
    ...?environment['PATH']?.split(Platform.isWindows ? ';' : ':'),
    if (home != null) '$home/.cargo/bin',
  ].any((folder) => folder != '' && File('$folder/$name').existsSync());
}

/// What a new app has of its own, so that nothing of the person's is written over.
const _written = [
  'pubspec.yaml',
  'analysis_options.yaml',
  'lib',
  'test',
  'web',
  'windows',
  'macos',
  'linux',
  'android',
  'ios',
];

/// In the app's folder while it is made: one that is still there tells of a run that was cut off.
File _making(Directory folder) => File('${folder.path}/.caney_create');

/// The first of what a new app writes that is in [folder] already.
String? inTheWay(Directory folder) => _written
    .where(
      (name) =>
          FileSystemEntity.typeSync('${folder.path}/$name') !=
          FileSystemEntityType.notFound,
    )
    .firstOrNull;

/// Fills [app], as `flutter create --empty` left it, from the caney in [caney], which [dependency] names in the app's
/// `pubspec.yaml`. What it answers did not go as it should.
List<String> fillApp(
  Directory app,
  Directory caney, {
  required String name,
  required String dependency,
  bool readme = true,
  bool forms = false,
}) {
  final title = titleOf(name);
  final template = Directory('${caney.path}/tool/new_app');
  final problems = <String>[];
  String words(String text) => text
      .replaceAll('\r\n', '\n')
      .replaceAll('new_app', name)
      .replaceAll('New app', title);
  void copy(String path, [String? to]) {
    final file = File('${app.path}/${to ?? path}')
      ..parent.createSync(recursive: true);
    file.writeAsStringSync(
      words(File('${template.path}/$path').readAsStringSync()),
    );
  }

  void copyAll(String folder, [String from = '']) {
    for (final file in Directory('${template.path}/$from$folder').listSync()) {
      final name = file.uri.pathSegments.last;
      copy('$from$folder/$name', '$folder/$name');
    }
  }

  void change(String path, String Function(String text) edit) {
    final file = File('${app.path}/$path');
    if (!file.existsSync()) return;
    final before = file.readAsStringSync().replaceAll('\r\n', '\n');
    final after = edit(before);
    if (after == before) {
      problems.add('$path is not as this version of caney knows it');
    }
    file.writeAsStringSync(after);
  }

  copy('pubspec.yaml');
  change(
    'pubspec.yaml',
    (text) => text.replaceFirst('    path: ../..', dependency),
  );
  if (readme) copy(forms ? 'forms/README.md' : 'README.md', 'README.md');
  copyAll('lib');
  copyAll('test');
  if (forms) {
    copyAll('lib', 'forms/');
    copyAll('test', 'forms/');
    final formsPath = caney.absolute.uri
        .resolve('packages/caney_forms')
        .toFilePath();
    final formsDependency = dependency.startsWith('    git:')
        ? '$dependency\n      path: packages/caney_forms'
        : '    path: ${jsonEncode(formsPath.replaceAll(r'\', '/'))}';
    change(
      'pubspec.yaml',
      (text) => text.replaceFirst(
        '\ndev_dependencies:',
        '  # The settings\' form. Its libraries are built by the app\'s own build, with Rust.\n'
            '  caney_forms:\n$formsDependency\n\n'
            '# guatiao_flutter names these two as released packages: all three are of one commit.\n'
            'dependency_overrides:\n'
            '${_guatiaoPackage('guatiao')}${_guatiaoPackage('guatiao_intake')}\n'
            'dev_dependencies:',
      ),
    );
  }

  if (Directory('${app.path}/web').existsSync()) {
    copy('web/index.html');
    copy('web/flutter_bootstrap.js');
    copyWebFiles(caney, Directory('${app.path}/web'));
    change(
      'web/manifest.json',
      (text) => text
          .replaceAll('"$name"', jsonEncode(title))
          .replaceAll('portrait-primary', 'any'),
    );
  }
  change(
    'linux/runner/my_application.cc',
    (text) => text.replaceFirst(
      'gtk_window_set_title(window, "$name")',
      'gtk_window_set_title(window, "$title")',
    ),
  );
  for (final folder in ['values', 'values-night']) {
    // Android frames the whole view when a key gives it the focus; the app marks what has it inside.
    change(
      'android/app/src/main/res/$folder/styles.xml',
      (text) => text.replaceFirstMapped(
        RegExp(r'( *)<item name="android:windowBackground">\?android.*\n'),
        (line) =>
            '${line[0]}${line[1]}<item name="android:defaultFocusHighlightEnabled">false</item>\n',
      ),
    );
  }
  problems.addAll(
    changeRunners(
      app,
      caney,
      flutter: _packageOf(app, 'flutter').parent.parent,
    ).problems,
  );
  return problems;
}

/// Flutter of the SDK whose Dart runs this, else the one on the PATH.
String _flutter() {
  final name = Platform.isWindows ? 'flutter.bat' : 'flutter';
  final roots = [
    // <flutter>/bin/cache/dart-sdk/bin/dart
    File(Platform.resolvedExecutable).parent.parent.parent.parent.parent.path,
    // Only then: a variable left from another Flutter has a Dart too old for the packages.
    ?Platform.environment['FLUTTER_ROOT'],
  ];
  for (final root in roots) {
    final file = File('$root/bin/$name');
    if (file.existsSync()) return file.path;
  }
  return name;
}

Future<int> _run(String program, List<String> arguments, String folder) async {
  final process = await Process.start(
    program,
    arguments,
    workingDirectory: folder,
    runInShell: Platform.isWindows,
    mode: ProcessStartMode.inheritStdio,
  );
  return process.exitCode;
}

/// The folder of the package [name] that the app in [app] depends on, once `flutter pub get` has run there.
Directory _packageOf(Directory app, String name) {
  final config = File('${app.path}/.dart_tool/package_config.json');
  final packages =
      (jsonDecode(config.readAsStringSync()) as Map)['packages'] as List;
  final root = packages.cast<Map>().firstWhere(
    (each) => each['name'] == name,
  )['rootUri'];
  return Directory.fromUri(config.absolute.uri.resolve('$root'));
}

/// The commit of the caney this command is of, or null.
Future<String?> _ownCommit() async {
  final built = commitIn(Platform.resolvedExecutable);
  if (built != null) return built;
  final library = await Isolate.resolvePackageUri(
    Uri.parse('package:caney/caney.dart'),
  );
  if (library == null) return null;
  final root = Directory.fromUri(library.resolve('..'));
  final cached = commitIn(root.path);
  if (cached != null) return cached;
  if (!FileSystemEntity.isDirectorySync('${root.path}/.git') &&
      !FileSystemEntity.isFileSync('${root.path}/.git')) {
    return null;
  }
  final asked = await Process.run('git', [
    '-C',
    root.path,
    'rev-parse',
    'HEAD',
  ]);
  return asked.exitCode == 0 ? '${asked.stdout}'.trim() : null;
}

Future<int> runCreate(List<String> arguments) async {
  final CreateRequest asked;
  try {
    asked = parseCreate(arguments);
  } on FormatException catch (error) {
    stderr
      ..writeln(error.message)
      ..writeln(_usage);
    return 2;
  }
  final app = Directory(asked.folder).absolute;
  if (_making(app).existsSync()) {
    stderr.writeln(
      '${app.path} is half made: the run that made it was cut off, or did not get its packages. Delete it and try again.',
    );
    return 1;
  }
  if (inTheWay(app) case final there?) {
    stderr.writeln(
      '${app.path} has $there already, and nothing is written over. Choose another folder.',
    );
    return 1;
  }
  if (asked.forms && !hasCargo(Platform.environment)) {
    stderr.writeln(
      'An app with --forms is built with Rust, and there is no cargo on the PATH or in ~/.cargo/bin. '
      'Install it from https://rustup.rs, or leave --forms out. Nothing was made.',
    );
    return 1;
  }
  final String dependency;
  if (asked.caney case final folder?) {
    final path = Directory(folder).absolute.uri.normalizePath().toFilePath();
    dependency = '    path: ${jsonEncode(path.replaceAll(r'\', '/'))}';
  } else {
    final commit = asked.ref ?? await _ownCommit();
    if (commit == null) {
      stderr.writeln('Give the commit of caney with --ref.');
      return 2;
    }
    dependency = '    git:\n      url: $_git\n      ref: $commit';
  }

  // Flutter writes over no file that is there; this keeps to it where the person's folder has its README already.
  final readme = !File('${app.path}/README.md').existsSync();
  final flutter = _flutter();
  stdout.writeln('Making ${app.path} ...');
  _making(app).createSync(recursive: true);
  // Its last words are about an app that is replaced below, so they are shown only where it failed.
  final made = await Process.run(flutter, [
    'create',
    '--no-pub',
    '--empty',
    '--project-name=${asked.name}',
    '--org=${asked.org}',
    '--platforms=${asked.platforms}',
    '--description=${titleOf(asked.name)}',
    app.path,
  ], runInShell: Platform.isWindows);
  if (made.exitCode != 0) {
    stderr.writeln('${made.stdout}${made.stderr}');
    return 1;
  }

  // The template comes from the very caney the app will have, so that one is fetched first.
  File('${app.path}/pubspec.yaml').writeAsStringSync(
    'name: ${asked.name}\nenvironment:\n  sdk: ">=3.15.0-0 <4.0.0"\ndependencies:\n  caney:\n$dependency\n',
  );
  Future<bool> get() async =>
      await _run(flutter, ['pub', 'get'], app.path) == 0;
  var fetched = await get();
  var problems = const <String>[];
  if (fetched) {
    final caney = _packageOf(app, 'caney');
    if (!Directory('${caney.path}/tool/new_app').existsSync()) {
      stderr.writeln(
        'That caney is from before it could make an app. Delete ${app.path} and give a later one with --ref.',
      );
      return 1;
    }
    if (asked.forms &&
        !Directory('${caney.path}/packages/caney_forms').existsSync()) {
      stderr.writeln(
        'That caney has no caney_forms package. Delete ${app.path} and give a later one with --ref.',
      );
      return 1;
    }
    problems = fillApp(
      app,
      caney,
      name: asked.name,
      dependency: dependency,
      readme: readme,
      forms: asked.forms,
    );
    fetched = await get();
  }
  if (!fetched) {
    stderr.writeln(
      'The packages could not be fetched (above is why), and ${app.path} is half made: delete it before another try. '
      'caney needs the Flutter that its tool/flutter.lock names, or a later one.',
    );
    return 1;
  }
  _making(app).deleteSync();
  for (final each in problems) {
    stderr.writeln('$each: compare it with caney\'s own documentation.');
  }
  stdout.writeln('''

${titleOf(asked.name)} is in ${app.path}. In that folder:

  flutter run -d ${asked.platforms.contains('web') ? 'chrome' : asked.platforms.split(',').first}
  flutter test

README.md there says what each file is for.''');
  return 0;
}

Future<void> main(List<String> arguments) async {
  exitCode = await runCreate(arguments);
}
