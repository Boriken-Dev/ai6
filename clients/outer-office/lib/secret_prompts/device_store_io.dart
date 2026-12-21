import 'dart:io';
import 'dart:typed_data';

import '../assistant/peer_dialer_io.dart'
    show findDialerProgram, makePrivate, peerHomeFor;
import 'device.dart';

PromptDeviceStore createStore({required bool ai6ctlFromPath}) {
  final peerHome = peerHomeFor(Platform.environment, Platform.operatingSystem);
  final path =
      '${Directory(peerHome).parent.path}${Platform.pathSeparator}secret-prompts';
  return DesktopPromptDeviceStore(path, ai6ctlFromPath: ai6ctlFromPath);
}

class DesktopPromptDeviceStore implements PromptDeviceStore {
  DesktopPromptDeviceStore(this.directory, {required this.ai6ctlFromPath});
  final String directory;
  final bool ai6ctlFromPath;
  String _path(String name) => '$directory${Platform.pathSeparator}$name';

  Future<Uint8List> _keyOperation([Uint8List? message]) async {
    final program = findDialerProgram(
      fromPath: ai6ctlFromPath,
      environment: Platform.environment,
      executableDirectory: File(Platform.resolvedExecutable).parent.path,
      operatingSystem: Platform.operatingSystem,
      exists: (path) => File(path).existsSync(),
    );
    if (program == null) {
      throw StateError(
        'The local ai6ctl program is required for the device key.',
      );
    }
    await makePrivate(directory);
    final process = await Process.start(program, [
      'secret-device',
      '--key',
      _path('device.key'),
      if (message != null) '--sign',
    ]);
    final output = process.stdout.expand((bytes) => bytes).toList();
    // Consume diagnostic output without reporting it or any message bytes.
    final diagnostics = process.stderr.drain<void>();
    if (message != null) process.stdin.add(message);
    await process.stdin.close();
    final exit = await process.exitCode;
    final bytes = await output;
    await diagnostics;
    if (exit != 0 || bytes.length != (message == null ? 91 : 64)) {
      throw StateError('The local device key could not be opened or used.');
    }
    return Uint8List.fromList(bytes);
  }

  @override
  Future<DeviceSigner> signer() async =>
      DeviceSigner(await _keyOperation(), _keyOperation);

  @override
  Future<String?> readTrust() async {
    final file = File(_path('trust.json'));
    return await file.exists() ? file.readAsString() : null;
  }

  @override
  Future<bool> saveTrust(String? expected, String value) async {
    await makePrivate(directory);
    final lock = await File(_path('trust.lock')).open(mode: FileMode.append);
    try {
      await lock.lock(FileLock.exclusive);
      if (await readTrust() != expected) return false;
      final temporary = File(_path('trust.new'));
      await temporary.writeAsString(value, flush: true);
      await temporary.rename(_path('trust.json'));
      return true;
    } finally {
      await lock.close();
    }
  }
}
