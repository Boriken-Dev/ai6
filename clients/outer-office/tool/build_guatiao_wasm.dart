import 'dart:convert';
import 'dart:io';

import 'build_browser_link.dart' show prepareBrowserNoise;

const _target = 'wasm32-unknown-unknown';

/// Builds the `wasm/` crate with the repository's `Cargo.lock` and the Rust that
/// `tools/sdk/sdk.lock` names. Run from `clients/outer-office`.
Future<void> main() async {
  try {
    await _buildModule();
  } on _Failed catch (failed) {
    stderr.writeln(failed.message);
    exitCode = 1;
    return;
  }
  await prepareBrowserNoise();
}

Future<void> _buildModule() async {
  final root = Directory.current.parent.parent.path;
  final lock = File('$root/tools/sdk/sdk.lock');
  if (!lock.existsSync()) {
    throw const _Failed('Run this from clients/outer-office.');
  }
  // The first `core rust` line is the default toolchain.
  final version = lock
      .readAsLinesSync()
      .map((line) => line.split(RegExp(r'\s+')))
      .firstWhere((f) => f.length > 2 && f[0] == 'core' && f[1] == 'rust')[2];

  // The toolchain's own cargo and rustc, whatever else is on PATH.
  final home = Platform.environment['CARGO_HOME'];
  final own = File('$home/bin/rustup${Platform.isWindows ? '.exe' : ''}');
  final rustup = home != null && own.existsSync() ? own.path : 'rustup';
  Future<String> which(String tool) async {
    final ProcessResult found;
    try {
      found = await Process.run(
        rustup,
        ['which', '--toolchain', version, tool],
        environment: {'RUSTUP_AUTO_INSTALL': '0'},
      );
    } on ProcessException {
      throw const _Failed(
        'rustup is not on PATH. Run tools/sdk/bootstrap and load its env.sh '
        'or env.ps1.',
      );
    }
    if (found.exitCode != 0) {
      throw _Failed(
        'Rust $version, which tools/sdk/sdk.lock names, is not installed. Run '
        'tools/sdk/bootstrap and load its env.sh or env.ps1.\n${found.stderr}',
      );
    }
    return (found.stdout as String).trim();
  }

  final cargo = await which('cargo');
  final rustc = await which('rustc');
  final sysroot = File(rustc).parent.parent.path;
  if (!Directory('$sysroot/lib/rustlib/$_target/lib').existsSync()) {
    throw _Failed(
      'Rust $version has no $_target target. Run tools/sdk/bootstrap, or '
      'rustup target add --toolchain $version $_target.',
    );
  }

  final environment = {'RUSTC': rustc};
  final manifest = '$root/Cargo.toml';
  final metadata = await Process.run(cargo, [
    'metadata',
    '--manifest-path',
    manifest,
    '--format-version',
    '1',
    '--no-deps',
  ], environment: environment);
  if (metadata.exitCode != 0) {
    throw _Failed('cargo metadata failed:\n${metadata.stderr}');
  }
  final targetDirectory =
      (jsonDecode(metadata.stdout as String)
              as Map<String, dynamic>)['target_directory']
          as String;

  final build = await Process.start(
    cargo,
    [
      'build',
      '--manifest-path',
      manifest,
      '--locked',
      '-p',
      'oo-guatiao',
      '--target',
      _target,
      '--release',
    ],
    environment: environment,
    mode: ProcessStartMode.inheritStdio,
  );
  if (await build.exitCode != 0) {
    throw const _Failed('The Guatiao WebAssembly module did not build.');
  }

  await Directory('web').create();
  await File('$targetDirectory/$_target/release/oo_guatiao.wasm')
      .copy('web/ai6_guatiao.wasm');
  stdout.writeln('Prepared the Guatiao WebAssembly protocol module.');
}

class _Failed implements Exception {
  const _Failed(this.message);

  final String message;
}
