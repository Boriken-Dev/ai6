import 'dart:io';

import 'login_start.dart';

/// [program] and [word] as an `Exec` line has them: quoted, its percent signs doubled, and then written as every string of a desktop entry is.
String execLine(String program, String word) {
  final quoted = program
      .replaceAllMapped(RegExp(r'[\\"$`]'), (match) => '\\${match[0]}')
      .replaceAll('%', '%%');
  return '"$quoted" $word'.replaceAll(r'\', r'\\');
}

/// Where the entry of [program] goes and what it starts, by the [environment] it runs in; null in a sandbox, which does not see the person's own
/// folder, and where there is no such folder.
///
/// What a package says of itself in the environment, every program started from it has too, so it counts only for a program that is in it.
({String folder, String program})? entryPlace(
  Map<String, String> environment,
  String program, {
  String sandbox = '/.flatpak-info',
}) {
  bool isIn(String? folder) =>
      folder != null &&
      folder.startsWith('/') &&
      program.startsWith('${_resolved(folder)}/');
  if (File(sandbox).existsSync() || isIn(environment['SNAP'])) return null;
  final home = environment['HOME'] ?? '';
  final config = environment['XDG_CONFIG_HOME'] ?? '';
  if (home.isEmpty && !config.startsWith('/')) return null;
  return (
    // A relative path there counts for nothing, says the specification.
    folder: '${config.startsWith('/') ? config : '$home/.config'}/autostart',
    // The program of an AppImage is in a folder that is gone once it ended.
    program: isIn(environment['APPDIR'])
        ? environment['APPIMAGE'] ?? program
        : program,
  );
}

// The program's own path has no links in it.
String _resolved(String folder) {
  try {
    return Directory(folder).resolveSymbolicLinksSync();
  } on FileSystemException {
    return folder.endsWith('/')
        ? folder.substring(0, folder.length - 1)
        : folder;
  }
}

/// A desktop entry in the person's autostart folder, which the desktop reads as they sign in.
final class LinuxLoginStart implements LoginStartSystem {
  LinuxLoginStart({
    required this.folder,
    required this.app,
    required this.name,
    required this.program,
    required this.word,
  });

  final String folder, app, name, program, word;

  File get _file => File('$folder/$app.desktop');

  @override
  Future<LoginStartState> state() async {
    final List<String> lines;
    try {
      lines = await _file.readAsLines();
    } on FileSystemException {
      return LoginStartState.off;
    }
    final entry = <String, String>{};
    var inside = false;
    for (final line in lines) {
      if (line.startsWith('[')) inside = line.trim() == '[Desktop Entry]';
      final at = line.indexOf('=');
      if (inside && at > 0 && !line.startsWith('#')) {
        entry[line.substring(0, at).trim()] = line.substring(at + 1).trim();
      }
    }
    // How a desktop's own settings turn one off.
    if (entry['Hidden'] == 'true' ||
        entry['X-GNOME-Autostart-enabled'] == 'false') {
      return LoginStartState.offByPerson;
    }
    return entry['Exec'] == execLine(program, word)
        ? LoginStartState.on
        : LoginStartState.another;
  }

  @override
  Future<void> set({required bool on}) async {
    final next = File('$folder/.$app.desktop.$pid');
    try {
      if (!on) {
        await _file.delete();
        return;
      }
      // A line cannot hold one.
      if (program.contains('\n')) return;
      await Directory(folder).create(recursive: true);
      await next.writeAsString(
        '[Desktop Entry]\n'
        'Type=Application\n'
        'Name=${name.replaceAll(r'\', r'\\').replaceAll('\n', ' ')}\n'
        'Exec=${execLine(program, word)}\n'
        'Terminal=false\n',
        flush: true,
      );
      // Whole or not at all, also for a desktop that reads it now.
      await next.rename(_file.path);
    } on FileSystemException {
      try {
        await next.delete();
      } on FileSystemException {
        // It was never made.
      }
    }
  }

  @override
  Future<bool> begun() async => false;
}
