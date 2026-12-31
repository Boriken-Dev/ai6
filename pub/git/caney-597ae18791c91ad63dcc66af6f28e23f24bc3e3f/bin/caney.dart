// What caney does from a command line.
//
//   dart run "caney@{git: https://github.com/Boriken-Dev/caney.git}" create my_app
//   dart run caney <command>, in an app that has caney
import 'dart:io';

import 'create.dart' show runCreate;
import 'fonts.dart' show runFonts;
import 'notices.dart' show runNotices;
import 'runner.dart' show runRunner;
import 'web.dart' show runWeb;

Future<void> main(List<String> arguments) async {
  final rest = arguments.skip(1).toList();
  switch (arguments.firstOrNull) {
    case 'create':
      exitCode = await runCreate(rest);
    case 'runner':
      exitCode = await runRunner(rest);
    case 'web':
      exitCode = await runWeb(rest);
    case 'fonts':
      exitCode = await runFonts(rest);
    case 'notices':
      exitCode = await runNotices(rest);
    default:
      stderr.writeln(
        '''
Usage: caney <command>

  create <folder>   makes a new app
  runner [folder]   makes the runners of `flutter create` start the engine with no window: the app makes its main window in Dart
  web               copies caney's files for the page into the app's web/ (run it where caney is a dependency)
  fonts             puts into web/ the fonts the web engine falls back to, so a build asks Google for none
  notices           writes the licences of the app's native parts, for Flutter's licence page''',
      );
      exitCode = 2;
  }
}
