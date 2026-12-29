import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/app_name.dart';
import 'package:outer_office/settings/settings_folder_io.dart';

/// The former and the present settings folder, under a temporary directory.
class _Folders {
  _Folders(this.root)
    : former = Directory(_join(root.path, ['com.example', 'Outer Office'])),
      next = Directory(_join(root.path, [ooPublisher, 'Outer Office']));

  final Directory root;
  final Directory former;
  final Directory next;

  static String _join(String base, List<String> parts) =>
      [base, ...parts].join(Platform.pathSeparator);

  static File file(Directory folder, String name) =>
      File(_join(folder.path, name.split('/')));

  static void write(Directory folder, Map<String, String> files) {
    for (final MapEntry(key: name, value: text) in files.entries) {
      file(folder, name)
        ..createSync(recursive: true)
        ..writeAsStringSync(text);
    }
  }

  /// Every file under the root, by its path from there, with its text.
  Map<String, String> all() => {
    for (final entry in root.listSync(recursive: true).whereType<File>())
      entry.path.substring(root.path.length + 1).replaceAll(r'\', '/'): entry
          .readAsStringSync(),
  };

  /// The folders beside the new one, itself included.
  List<String> besideNext() => next.parent.existsSync()
      ? [
          for (final entry in next.parent.listSync())
            entry.uri.pathSegments.lastWhere((part) => part.isNotEmpty),
        ]
      : const [];

  Future<CarriedOver> carry({
    Future<void> Function(File from, String to)? copy,
  }) => copy == null
      ? carryOverSettings(support: () async => next.path, windows: true)
      : carryOverSettings(
          support: () async => next.path,
          windows: true,
          copy: copy,
        );
}

const _kept = {
  'shared_preferences.json': '{"flutter.oo.pre_sign_in_look":"office"}',
  'more/kept.txt': 'kept',
};

Map<String, String> _under(String folder, Map<String, String> files) => {
  for (final MapEntry(key: name, value: text) in files.entries)
    '$folder/$name': text,
};

final _former = _under('com.example/Outer Office', _kept);

void main() {
  late _Folders folders;

  setUp(() {
    folders = _Folders(Directory.systemTemp.createTempSync('oo-settings-'));
  });
  tearDown(() => folders.root.deleteSync(recursive: true));

  for (final made in [false, true]) {
    test('the former folder is copied to a new one that '
        '${made ? 'is empty' : 'does not exist'}', () async {
      _Folders.write(folders.former, _kept);
      // Asking Windows for the folder creates it.
      if (made) folders.next.createSync(recursive: true);

      expect(await folders.carry(), CarriedOver.copied);

      expect(folders.all(), {
        ..._former,
        ..._under('$ooPublisher/Outer Office', _kept),
      });
      expect(folders.besideNext(), ['Outer Office']);
    });
  }

  test('a new folder that holds something is not written over', () async {
    _Folders.write(folders.former, _kept);
    const own = {'shared_preferences.json': '{}'};
    _Folders.write(folders.next, own);

    expect(await folders.carry(), CarriedOver.kept);

    expect(folders.all(), {
      ..._former,
      ..._under('$ooPublisher/Outer Office', own),
    });
  });

  test('a second start copies nothing', () async {
    _Folders.write(folders.former, _kept);
    expect(await folders.carry(), CarriedOver.copied);
    _Folders.file(
      folders.next,
      'shared_preferences.json',
    ).writeAsStringSync('{"flutter.oo.pre_sign_in_look":"sis"}');

    expect(await folders.carry(), CarriedOver.kept);

    expect(
      _Folders.file(folders.next, 'shared_preferences.json').readAsStringSync(),
      '{"flutter.oo.pre_sign_in_look":"sis"}',
    );
  });

  test('with no former folder, or an empty one, nothing is done', () async {
    expect(await folders.carry(), CarriedOver.nothing);
    folders.former.createSync(recursive: true);
    expect(await folders.carry(), CarriedOver.nothing);
    expect(folders.all(), isEmpty);
    expect(folders.besideNext(), isEmpty);
  });

  final broken = <String, Future<void> Function(File, String)>{
    'reads back otherwise': (from, to) async {
      await from.copy(to);
      await File(to).writeAsString('cut', mode: FileMode.append);
    },
    'fails after the first file': () {
      var copied = 0;
      return (File from, String to) async {
        if (copied++ > 0) throw const FileSystemException('full');
        await from.copy(to);
      };
    }(),
  };
  for (final MapEntry(key: how, value: copy) in broken.entries) {
    test('a copy that $how leaves the new folder empty', () async {
      _Folders.write(folders.former, _kept);
      folders.next.createSync(recursive: true);

      expect(await folders.carry(copy: copy), CarriedOver.failed);

      expect(folders.all(), _former);
      expect(folders.besideNext(), ['Outer Office']);
      expect(folders.next.listSync(), isEmpty);
    });
  }

  test('only Windows has the folder', () async {
    _Folders.write(folders.former, _kept);
    var asked = false;

    expect(
      await carryOverSettings(
        support: () async {
          asked = true;
          return folders.next.path;
        },
        windows: false,
      ),
      CarriedOver.nothing,
    );
    expect(asked, isFalse);
  });

  test('a build that names another publisher copies nothing', () async {
    _Folders.write(folders.former, _kept);
    final other = [folders.root.path, 'Another', 'Outer Office'];

    expect(
      await carryOverSettings(
        support: () async => other.join(Platform.pathSeparator),
        windows: true,
      ),
      CarriedOver.nothing,
    );
    expect(folders.all(), _former);
  });

  test('the Windows runner names the publisher the copy goes to', () {
    final resources = File('windows/runner/Runner.rc').readAsStringSync();
    String value(String name) =>
        RegExp('VALUE "$name", "([^"]*)"').firstMatch(resources)![1]!;

    expect(value('CompanyName'), ooPublisher);
    expect(value('ProductName'), 'Outer Office');
    expect(value('LegalCopyright'), contains(ooPublisher));
  });

  // The desktop start opens real windows, so its order is read from the source.
  test('the desktop app copies the folder before it reads a preference', () {
    final main = File('lib/main.dart').readAsStringSync();
    final start = main.substring(main.indexOf('Future<void> _startDesktop('));
    final copied = start.indexOf('await carryOverSettings();');

    expect(copied, isNonNegative);
    expect(copied, lessThan(start.indexOf('SharedPreferences.getInstance')));
  });
}
