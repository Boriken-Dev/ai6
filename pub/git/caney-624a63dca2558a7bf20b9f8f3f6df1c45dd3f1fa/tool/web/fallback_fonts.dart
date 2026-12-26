// Puts the fonts the web engine falls back to in a build, from a folder the app names. It downloads nothing.
//
//   dart tool/web/fallback_fonts.dart --from <folder> --to build/web [--flutter <flutter root>] [--strict]
//
// The engine asks for each file at `assets/fonts/fallback/<path>` (what caney's bootstrap passes as `fontFallbackBaseUrl`), the
// paths being those of Google's font host without its `/s/`, such as `notosans/v36/<name>.ttf`. <folder> holds files by those
// paths. The list of paths is the engine's own, read from the Flutter SDK the build is made with (`--flutter`, else the SDK this
// `dart` belongs to), so it is the right one for that Flutter. A path <folder> lacks is listed and left out: the engine gets a 404 for
// it and draws the glyphs it would have given as the missing-glyph box. `--strict` exits with 1 when any is lacking.
import 'dart:io';

/// The relative paths of the font files the engine of the Flutter at [flutterRoot] can ask for.
List<String> engineFontFiles(Directory flutterRoot) {
  final engine = ['_engine/engine', 'ui/src/engine']
      .map(
        (each) => Directory(
          '${flutterRoot.path}/bin/cache/flutter_web_sdk/lib/$each',
        ),
      )
      .firstWhere(
        (each) => each.existsSync(),
        orElse: () => throw FileSystemException(
          'The web engine of this Flutter is not in the SDK; run `flutter precache --web`',
          flutterRoot.path,
        ),
      );
  final paths = <String>{};
  final list = File('${engine.path}/font_fallback_data.dart')
      .readAsStringSync();
  paths.addAll(
    RegExp(r"'([a-z0-9]+/v\d+/[^']+)'")
        .allMatches(list)
        .map((each) => each.group(1)!),
  );
  final roboto = File('${engine.path}/primitives/font_collection.dart')
      .readAsStringSync();
  paths.addAll(
    RegExp(r"resolve\('([a-z0-9]+/v\d+/[^']+)'\)")
        .allMatches(roboto)
        .map((each) => each.group(1)!),
  );
  if (paths.isEmpty) {
    throw StateError(
      'No font files found in the engine of ${flutterRoot.path}',
    );
  }
  return paths.toList()..sort();
}

/// Copies each of [wanted] that [from] has to `<to>/assets/fonts/fallback/`; returns the paths [from] lacks.
List<String> placeFallbackFonts({
  required Directory from,
  required Directory to,
  required List<String> wanted,
}) {
  final missing = <String>[];
  for (final path in wanted) {
    final source = File('${from.path}/$path');
    if (!source.existsSync()) {
      missing.add(path);
      continue;
    }
    final target = File('${to.path}/assets/fonts/fallback/$path');
    target.parent.createSync(recursive: true);
    source.copySync(target.path);
  }
  return missing;
}

Directory _flutterRoot() {
  final dart = File(Platform.resolvedExecutable);
  // <root>/bin/cache/dart-sdk/bin/dart
  return dart.parent.parent.parent.parent.parent;
}

int main(List<String> arguments) {
  String? from;
  String? to;
  String? flutter;
  var strict = false;
  for (var i = 0; i < arguments.length; i++) {
    switch (arguments[i]) {
      case '--from':
        from = i + 1 < arguments.length ? arguments[++i] : null;
      case '--to':
        to = i + 1 < arguments.length ? arguments[++i] : null;
      case '--flutter':
        flutter = i + 1 < arguments.length ? arguments[++i] : null;
      case '--strict':
        strict = true;
      default:
        stderr.writeln('Unknown argument ${arguments[i]}');
        return 2;
    }
  }
  if (from == null || to == null) {
    stderr.writeln(
      'Usage: dart tool/web/fallback_fonts.dart --from <folder> --to <build/web> [--flutter <root>] [--strict]',
    );
    return 2;
  }
  if (!Directory(from).existsSync()) {
    stderr.writeln('No folder $from');
    return 2;
  }
  final List<String> wanted;
  try {
    wanted = engineFontFiles(
      flutter == null ? _flutterRoot() : Directory(flutter),
    );
  } on FileSystemException catch (error) {
    stderr.writeln('${error.message}: ${error.path}');
    return 2;
  }
  final missing = placeFallbackFonts(
    from: Directory(from),
    to: Directory(to),
    wanted: wanted,
  );
  stdout.writeln(
    '${wanted.length - missing.length} of ${wanted.length} font files placed in $to/assets/fonts/fallback/',
  );
  if (missing.isNotEmpty) {
    stdout.writeln(
      'Lacking in $from (the engine gets a 404, and its glyphs show as the missing-glyph box):',
    );
    missing.forEach(stdout.writeln);
  }
  return strict && missing.isNotEmpty ? 1 : 0;
}
