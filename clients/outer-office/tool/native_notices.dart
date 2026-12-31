// Writes assets/native_notices.txt, the licence page's texts beside the Dart packages': the
// crates of Guatiao's native libraries, which the web build's module links too, and licences/.
//
//   flutter pub get && dart run tool/native_notices.dart [--check]
//
// Run it after the guatiao pin of pubspec.lock moves. It needs cargo, and the network where
// cargo has not fetched the crates.

import 'dart:io';

const _targets = [
  'x86_64-unknown-linux-gnu',
  'aarch64-unknown-linux-gnu',
  'x86_64-pc-windows-msvc',
  'aarch64-pc-windows-msvc',
  'aarch64-linux-android',
  'wasm32-unknown-unknown',
];

/// The crates the three build hooks build and wasm/ links, with their features.
const _crates = {
  'guatiao': ['load', 'regex'],
  'guatiao-intake': <String>[],
  'guatiao-serde': ['exact-numbers', 'toml', 'yaml'],
};

/// Guatiao has no lock file of its own, so a crate that only names the three stands for them.
/// Cargo takes it for the app's own and lists what it depends on.
String _standIn(String revision) => [
  '[package]',
  'name = "outer-office-native"',
  'version = "0.0.0"',
  'edition = "2021"',
  'publish = false',
  '[lib]',
  'path = "lib.rs"',
  '[dependencies]',
  for (final MapEntry(key: name, value: features) in _crates.entries)
    '$name = { git = "https://github.com/Boriken-Dev/guatiao", rev = "$revision", '
        'features = [${features.map((each) => '"$each"').join(', ')}] }',
  '[workspace]',
  '',
].join('\n');

Future<void> _run(String program, List<String> arguments) async {
  final process = await Process.start(
    program,
    arguments,
    mode: ProcessStartMode.inheritStdio,
  );
  final code = await process.exitCode;
  if (code != 0) exit(code);
}

Future<void> main(List<String> arguments) async {
  final revision = RegExp(
    r'path: "bindings/dart/guatiao"\s+ref: \S+\s+resolved-ref: "?([0-9a-f]{40})',
  ).firstMatch(File('pubspec.lock').readAsStringSync())?[1];
  if (revision == null) {
    stderr.writeln('pubspec.lock names no revision of guatiao.');
    exit(1);
  }
  const folder = 'build/native_notices';
  Directory(folder).createSync(recursive: true);
  File('$folder/Cargo.toml').writeAsStringSync(_standIn(revision));
  File('$folder/lib.rs').writeAsStringSync('');
  // AI6's versions, so that the module's crates are named as it is built.
  File('../../Cargo.lock').copySync('$folder/Cargo.lock');
  // Fits the copied lock to the stand-in; its own output is not wanted.
  final fitted = await Process.run('cargo', [
    'metadata',
    '--format-version',
    '1',
    '--manifest-path',
    '$folder/Cargo.toml',
  ]);
  if (fitted.exitCode != 0) {
    stderr.write(fitted.stderr);
    exit(fitted.exitCode);
  }
  await _run(Platform.resolvedExecutable, [
    'run',
    'caney:notices',
    '--manifest',
    '$folder/Cargo.toml',
    for (final target in _targets) ...['--target', target],
    '--texts',
    'licences',
    ...arguments,
  ]);
}
