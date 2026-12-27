import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/notices/app_icon_io.dart';
import 'package:outer_office/notices/app_icon_stub.dart' as browser;

void main() {
  late Directory build;

  setUp(() {
    build = Directory.systemTemp.createTempSync('oo-icon-');
    addTearDown(() => build.deleteSync(recursive: true));
  });

  File program() =>
      File('${build.path}${Platform.pathSeparator}outer_office.exe');

  void putIcon() {
    final icon = File(
      [
        build.path,
        'data',
        'flutter_assets',
        'assets',
        'brand',
        'outer-office-notice.png',
      ].join(Platform.pathSeparator),
    );
    icon.createSync(recursive: true);
  }

  test('Windows is given the absolute path of the picture in the build', () {
    putIcon();
    final path = appIconPath(executable: program().path, onWindows: true);
    expect(path, isNotNull);
    expect(File(path!).isAbsolute, isTrue);
    expect(path, endsWith('outer-office-notice.png'));
    expect(File(path).existsSync(), isTrue);
  });

  test('a run that holds no such file leaves Windows its own icon', () {
    expect(appIconPath(executable: program().path, onWindows: true), isNull);
  });

  test('another platform names no icon, and a browser has no file', () {
    putIcon();
    expect(appIconPath(executable: program().path, onWindows: false), isNull);
    expect(browser.appIconPath(), isNull);
  });
}
