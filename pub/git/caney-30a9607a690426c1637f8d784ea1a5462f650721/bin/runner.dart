// Changes the runners that `flutter create` made, on Windows and macOS, into ones that start the engine with no window: the app makes its main
// window in Dart (`WindowsHost.run(mainWindow:)`), and may live with none. Linux keeps Flutter's own, which serves both.
//
//   dart run caney:runner [folder] [--check]
import 'dart:io';
import 'dart:isolate';

const _usage = '''
Usage: dart run caney:runner [folder] [--check]

  folder    the app's, with its windows/ and macos/ as `flutter create` made them (default: this one)
  --check   changes nothing, and says whether there is something to change (exit code 1)''';

/// What changing the runners of an app came to: the files changed, or why none was. `notes` is for the person: what the app has to do now.
typedef RunnerChange = ({
  List<String> changed,
  List<String> problems,
  List<String> notes,
});

/// Gives [app] runners that start the engine alone, from the caney in [caney]. A second time changes nothing. One file that is not as the
/// `flutter create` of [flutter] writes it, or cannot be written, is a problem, and then no file is changed.
RunnerChange changeRunners(
  Directory app,
  Directory caney, {
  required Directory flutter,
  bool write = true,
}) {
  final templates = '${flutter.path}/packages/flutter_tools/templates/app';
  final texts = <String, String?>{};
  final problems = <String>[], notes = <String>[];

  // [edit] gives null where the file is not known.
  void change(String path, String? Function(String text) edit) {
    final file = File('${app.path}/$path');
    if (!file.existsSync()) {
      problems.add('$path is not there');
      return;
    }
    final before = _text(file);
    final after = edit(before);
    if (after == null) {
      problems.add('$path is not as this version of caney knows it');
    } else if (after != before) {
      texts[path] = after;
    }
  }

  // What is a person's own in one of these would be gone, and nothing would say so.
  void remove(String path) {
    final file = File('${app.path}/$path');
    if (!file.existsSync()) return;
    if (_text(file) == _template(templates, path)) {
      texts[path] = null;
    } else {
      problems.add(
        '$path would be deleted, and is not as this Flutter writes it: move what is yours in it elsewhere, then delete it',
      );
    }
  }

  (String title, String size)? window;
  if (Directory('${app.path}/windows').existsSync()) {
    change('windows/runner/main.cpp', (text) {
      if (_windowsWindow.firstMatch(text) case final made?) {
        window = (made[3]!, '${made[1]}, ${made[2]}');
      }
      return _windowsMain(text);
    });
    change('windows/runner/CMakeLists.txt', _windowsFiles);
    for (final name in ['flutter_window', 'win32_window']) {
      remove('windows/runner/$name.cpp');
      remove('windows/runner/$name.h');
    }
  }
  if (Directory('${app.path}/macos').existsSync()) {
    // In a macos/ of its own the new app's folder would get Flutter's generated files.
    final delegate = _text(
      File('${caney.path}/tool/new_app/AppDelegate.swift'),
    );
    change('macos/Runner/AppDelegate.swift', (text) {
      if (text == delegate.replaceFirst(_reopenMethod, '')) return delegate;
      // The engine started with the window that goes: nothing else would start it.
      if (_startsEngine(text)) {
        if (!text.contains(_reopen)) {
          notes.add(
            'macos/Runner/AppDelegate.swift is your own: without the `$_reopen` of caney\'s tool/new_app/AppDelegate.swift a press on the '
            'icon in the Dock does not bring a hidden window back.',
          );
        }
        return text;
      }
      return text.trim() == _macosDelegate.trim() ? delegate : null;
    });
    // The window of the stock runner goes: with one made before Dart runs, the app could open no other.
    const menu = 'macos/Runner/Base.lproj/MainMenu.xib';
    change(menu, (text) => _macosMenu(text, _template(templates, menu)));
    change('macos/Runner.xcodeproj/project.pbxproj', (text) {
      final lines = RegExp(r'.*MainFlutterWindow\.swift.*\n');
      final count = lines.allMatches(text).length;
      return count == 0 || count == 4 ? text.replaceAll(lines, '') : null;
    });
    remove('macos/Runner/MainFlutterWindow.swift');
  }

  if (problems.isEmpty && write) problems.addAll(_write(app, texts));
  if (problems.isNotEmpty) {
    return (changed: const [], problems: problems, notes: const []);
  }
  if (texts.containsKey('windows/runner/main.cpp') ||
      texts.containsKey('macos/Runner/AppDelegate.swift')) {
    final (title, size) = window ?? ('...', '...');
    notes.insert(
      0,
      'No runner makes a window any more. The app has to, or nothing is on the screen:\n'
      '  WindowsHost.run(app, mainWindow: const MainWindow(title: \'$title\', size: Size($size)));',
    );
  }
  return (changed: [...texts.keys], problems: const [], notes: notes);
}

String _text(File file) => file.readAsStringSync().replaceAll('\r\n', '\n');

/// The file of [path] as `flutter create` writes it, but for its names.
String? _template(String templates, String path) {
  final file = File(
    '$templates/${path.replaceFirstMapped(RegExp('^[a-z]+'), (it) => '${it[0]}.tmpl')}',
  );
  return file.existsSync() ? _text(file) : null;
}

/// Writes [texts], null for a file that goes, or puts back what was there and says why.
List<String> _write(Directory app, Map<String, String?> texts) {
  final before = <File, List<int>>{};
  try {
    for (final MapEntry(key: path, value: text) in texts.entries) {
      final file = File('${app.path}/$path');
      before[file] = file.readAsBytesSync();
      text == null ? file.deleteSync() : file.writeAsStringSync(text);
    }
    return const [];
  } on FileSystemException catch (error) {
    final problems = [
      '${error.path} could not be written: ${error.osError?.message ?? error.message}',
    ];
    for (final MapEntry(key: file, value: bytes) in before.entries) {
      try {
        // The one that failed is as it was, most often, and still not to be written.
        if (file.existsSync() && _same(file.readAsBytesSync(), bytes)) continue;
        file.writeAsBytesSync(bytes);
      } on FileSystemException {
        problems.add('${file.path} could not be put back as it was');
      }
    }
    return problems;
  }
}

bool _same(List<int> a, List<int> b) =>
    a.length == b.length && !a.indexed.any((it) => it.$2 != b[it.$1]);

// The name and the size are what an app changes of it.
final _windowsWindow = RegExp(
  r'  FlutterWindow window\(project\);\n'
  r'  Win32Window::Point origin\(\d+, \d+\);\n'
  r'  Win32Window::Size size\((\d+), (\d+)\);\n'
  r'  if \(!window\.Create\(L"([^"\n]*)", origin, size\)\) \{\n'
  r'    return EXIT_FAILURE;\n'
  r'  \}\n'
  r'  window\.SetQuitOnClose\(true\);\n',
);

String? _windowsMain(String text) {
  if (text.contains('engine->Run()') && !text.contains('FlutterWindow')) {
    return text;
  }
  const includes =
      '#include <flutter/dart_project.h>\n'
      '#include <flutter/flutter_view_controller.h>\n'
      '#include <windows.h>\n'
      '\n'
      '#include "flutter_window.h"\n';
  if (_windowsWindow.allMatches(text).length != 1 || !text.contains(includes)) {
    return null;
  }
  return text
      .replaceFirst(
        includes,
        '#include <flutter/dart_project.h>\n'
        '#include <flutter/flutter_engine.h>\n'
        '#include <windows.h>\n'
        '\n'
        '#include <memory>\n'
        '\n'
        '#include "flutter/generated_plugin_registrant.h"\n',
      )
      .replaceFirst(
        _windowsWindow,
        '  // The engine alone: the app makes its main window in Dart, and ends the\n'
        '  // process itself.\n'
        '  auto engine = std::make_shared<flutter::FlutterEngine>(project);\n'
        '  RegisterPlugins(engine.get());\n'
        '  if (!engine->Run()) {\n'
        '    return EXIT_FAILURE;\n'
        '  }\n',
      );
}

String? _windowsFiles(String text) {
  const names = ['  "flutter_window.cpp"\n', '  "win32_window.cpp"\n'];
  final there = names.where(text.contains).length;
  if (there == 0 && text.contains('  "main.cpp"\n')) return text;
  if (there != names.length) return null;
  return names.fold(text, (rest, name) => rest!.replaceFirst(name, ''));
}

final _macosWindow = RegExp(
  r' *<window [^\n]*customClass="MainFlutterWindow"[^\n]*\n'
  r'(?:[^\n]*\n)*? *</window>\n',
);

String? _macosMenu(String text, String? template) {
  if (!text.contains('MainFlutterWindow') &&
      !text.contains('mainFlutterWindow')) {
    return text;
  }
  // A window that a person changed there is theirs.
  if (template == null ||
      _macosWindow.firstMatch(text)?[0] !=
          _macosWindow.firstMatch(template)?[0]) {
    return null;
  }
  final after = text
      .replaceFirst(RegExp(r' *<outlet property="mainFlutterWindow".*\n'), '')
      .replaceFirst(_macosWindow, '');
  return after.contains(RegExp('[Mm]ainFlutterWindow')) ? null : after;
}

const _reopen = 'applicationShouldHandleReopen';
final _reopenMethod = RegExp(
  '(?:  ///[^\\n]*\\n)*  override func $_reopen(?:[^\\n]*\\n)*?  }\\n\\n',
);

bool _startsEngine(String delegate) {
  final code = delegate.replaceAll(RegExp(r'//[^\n]*|/\*[\s\S]*?\*/'), '');
  return code.contains('FlutterEngine(') &&
      code.contains('.run(withEntrypoint:');
}

const _macosDelegate = '''
import Cocoa
import FlutterMacOS

@main
class AppDelegate: FlutterAppDelegate {
  override func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
    return true
  }

  override func applicationSupportsSecureRestorableState(_ app: NSApplication) -> Bool {
    return true
  }
}
''';

Future<int> runRunner(List<String> arguments) async {
  String? folder;
  var check = false;
  for (final each in arguments) {
    if (each == '--check') {
      check = true;
    } else if (each.startsWith('-') || folder != null) {
      stderr
        ..writeln('Unknown argument $each')
        ..writeln(_usage);
      return 2;
    } else {
      folder = each;
    }
  }
  final app = Directory(folder ?? '.');
  if (![
    'windows',
    'macos',
    'linux',
  ].any((name) => Directory('${app.path}/$name').existsSync())) {
    stderr.writeln(
      'There is no windows/, macos/ or linux/ in ${app.absolute.path}: `flutter create` makes them.',
    );
    return 2;
  }
  Future<Uri?> library(String name) =>
      Isolate.resolvePackageUri(Uri.parse('package:$name/$name.dart'));
  final caney = await library('caney');
  // It has no library of its own name, and none is read.
  final flutter = await library('flutter');
  if (caney == null || flutter == null) {
    stderr.writeln('Could not resolve package:caney and package:flutter.');
    return 2;
  }
  if (!Directory('${app.path}/windows').existsSync() &&
      !Directory('${app.path}/macos').existsSync()) {
    stdout.writeln(
      'Nothing to change: the runner of Linux serves an app that makes its main window in Dart as it is.',
    );
    return 0;
  }
  final change = changeRunners(
    app,
    Directory.fromUri(caney.resolve('..')),
    flutter: Directory.fromUri(flutter.resolve('../../..')),
    write: !check,
  );
  if (change.problems.isNotEmpty) {
    for (final each in change.problems) {
      stderr.writeln(each);
    }
    stderr.writeln(
      'Nothing was changed. A file named above was changed by hand, or was made by another Flutter than the one that runs this.',
    );
    return 1;
  }
  if (change.changed.isEmpty) {
    stdout.writeln('The runners start the engine alone already.');
    change.notes.forEach(stdout.writeln);
    return 0;
  }
  for (final each in change.changed) {
    stdout.writeln('${check ? 'to change' : 'changed'}: $each');
  }
  change.notes.forEach(stdout.writeln);
  return check ? 1 : 0;
}

Future<void> main(List<String> arguments) async {
  exitCode = await runRunner(arguments);
}
