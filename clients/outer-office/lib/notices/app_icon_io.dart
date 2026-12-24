import 'dart:io';

/// Where the app's picture is, in a build's `data/flutter_assets`, beside the program.
const _icon = [
  'data',
  'flutter_assets',
  'assets',
  'brand',
  'outer-office-256.png',
];

/// The absolute path of the app's own icon, for Windows to show beside the app's name on a
/// notice; null elsewhere, where the platform has its own, and null when the build holds no such
/// file (a run from source), so Windows keeps the icon it has.
///
/// [executable] and [onWindows] are for a test.
String? appIconPath({String? executable, bool? onWindows}) {
  if (!(onWindows ?? Platform.isWindows)) return null;
  final program = File(executable ?? Platform.resolvedExecutable);
  final icon = File(
    [program.parent.absolute.path, ..._icon].join(Platform.pathSeparator),
  );
  return icon.existsSync() ? icon.path : null;
}
