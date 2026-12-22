import 'dart:io';

/// The person's Downloads folder, or their home folder when it has none; null when the
/// environment names no home.
String? downloadsFolder() {
  final home =
      Platform.environment['USERPROFILE'] ?? Platform.environment['HOME'];
  if (home == null || home.isEmpty) return null;
  final downloads = Directory('$home${Platform.pathSeparator}Downloads');
  return downloads.existsSync() ? downloads.path : home;
}
