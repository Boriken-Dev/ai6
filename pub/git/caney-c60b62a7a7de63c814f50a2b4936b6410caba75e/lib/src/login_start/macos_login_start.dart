import 'package:flutter/services.dart';

import 'login_start.dart';

/// `SMAppService` of macOS 13, through caney's plug-in (`macos/caney/Sources/caney/CaneyLoginStart.swift`) over the `caney/login` channel. It
/// starts the app itself with no arguments, so the plug-in says whether a start was one at sign-in.
final class MacLoginStart implements LoginStartSystem {
  const MacLoginStart();

  static const _channel = MethodChannel('caney/login');

  Future<Object?> _call(String method, [Object? arguments]) async {
    try {
      return await _channel.invokeMethod<Object?>(method, arguments);
    } on MissingPluginException {
      return null;
    }
  }

  @override
  Future<LoginStartState> state() async => switch (await _call('state')) {
    'on' => LoginStartState.on,
    'off' => LoginStartState.off,
    'offByPerson' => LoginStartState.offByPerson,
    _ => LoginStartState.notHere,
  };

  @override
  Future<void> set({required bool on}) => _call('set', on);

  @override
  Future<bool> begun() async => await _call('begun') == true;
}
