// Copies or checks the shared web files (`caney_bootstrap.js`, `caney_mode.js`, `caney_splash.css`, `caney_splash.js`) from
// caney into an app's `web/` folder, without touching `flutter_bootstrap.js` or `index.html`.
//
//   dart run caney:web [--to web] [--check]
import 'dart:io';
import 'dart:isolate';

const _sharedFiles = [
  'caney_bootstrap.js',
  'caney_mode.js',
  'caney_splash.css',
  'caney_splash.js',
];

String _normalizeLf(String text) => text.replaceAll('\r\n', '\n');

/// Copies the shared files of the caney in [package] to [target].
void copyWebFiles(Directory package, Directory target) {
  target.createSync(recursive: true);
  for (final name in _sharedFiles) {
    final source = File('${package.path}/tool/web/$name');
    File('${target.path}/$name')
        .writeAsStringSync(_normalizeLf(source.readAsStringSync()));
  }
}

Future<int> runWeb(List<String> arguments) async {
  var to = 'web';
  var check = false;
  for (var i = 0; i < arguments.length; i++) {
    switch (arguments[i]) {
      case '--to':
        if (i + 1 >= arguments.length) {
          stderr.writeln('Missing folder after --to');
          return 2;
        }
        to = arguments[++i];
      case '--check':
        check = true;
      default:
        stderr.writeln('Unknown argument ${arguments[i]}');
        stderr.writeln('Usage: dart run caney:web [--to web] [--check]');
        return 2;
    }
  }

  final libUri = await Isolate.resolvePackageUri(
    Uri.parse('package:caney/caney.dart'),
  );
  if (libUri == null) {
    stderr.writeln('Could not resolve package:caney.');
    return 2;
  }
  final sourceRoot = libUri.resolve('../tool/web/');
  final sourceDir = Directory.fromUri(sourceRoot);
  if (!sourceDir.existsSync()) {
    stderr.writeln('Missing package web directory: ${sourceDir.path}');
    return 2;
  }

  final targetDir = Directory(to);
  if (check) {
    final problems = <String>[];
    for (final name in _sharedFiles) {
      final source = File.fromUri(sourceRoot.resolve(name));
      final target = File('${targetDir.path}/$name');
      if (!target.existsSync()) {
        problems.add('$name: missing');
        continue;
      }
      final expected = _normalizeLf(source.readAsStringSync());
      final actual = _normalizeLf(target.readAsStringSync());
      if (actual != expected) {
        problems.add('$name: differs');
      }
    }
    if (problems.isNotEmpty) {
      for (final line in problems) {
        stderr.writeln(line);
      }
      return 1;
    }
    stdout.writeln('All ${_sharedFiles.length} web files match in $to.');
    return 0;
  }

  copyWebFiles(Directory.fromUri(libUri.resolve('..')), targetDir);
  stdout.writeln('Copied ${_sharedFiles.length} web files to $to.');
  return 0;
}

Future<void> main(List<String> arguments) async {
  exitCode = await runWeb(arguments);
}
