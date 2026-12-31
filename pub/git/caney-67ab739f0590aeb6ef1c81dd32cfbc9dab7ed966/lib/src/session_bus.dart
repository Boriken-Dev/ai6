import 'dart:io';

/// Whether there is something at [path].
bool socketThere(String path) =>
    FileStat.statSync(path).type != FileSystemEntityType.notFound;

/// The session bus's address as [environment] gives it, or null: the first of `DBUS_SESSION_BUS_ADDRESS`, else the socket in
/// `XDG_RUNTIME_DIR` where [socketExists] finds one.
String? sessionBusAddress(
  Map<String, String> environment, {
  bool Function(String path) socketExists = socketThere,
}) {
  final address = environment['DBUS_SESSION_BUS_ADDRESS'];
  if (address != null) {
    for (final part in address.split(';')) {
      if (part.isNotEmpty) return part;
    }
  }
  final runtime = environment['XDG_RUNTIME_DIR'];
  if (runtime != null && runtime.isNotEmpty) {
    final socket = '$runtime/bus';
    if (socketExists(socket)) return 'unix:path=$socket';
  }
  return null;
}
