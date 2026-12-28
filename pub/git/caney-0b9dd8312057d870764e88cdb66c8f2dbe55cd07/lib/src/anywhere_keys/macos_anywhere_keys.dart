import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart' show SingleActivator;

import '../shell/anywhere_key.dart';
import 'anywhere_system.dart';

/// Carbon's hot keys, which need no permission of the person's, through caney's plug-in
/// (`macos/caney/Sources/caney/CaneyAnywhereKeys.swift`) over the `caney/keys` channel.
final class MacAnywhereKeys implements AnywhereSystem {
  static const _channel = MethodChannel('caney/keys');

  AnywhereHost? _host;

  @override
  Future<Map<String, AnywhereKey>> set(
    List<AnywhereWish> wishes,
    AnywhereHost host,
  ) async {
    _host = host;
    _channel.setMethodCallHandler(_heard);
    final Map<Object?, Object?>? answers;
    try {
      answers = await _channel.invokeMethod<Map<Object?, Object?>>('set', [
        for (final wish in wishes) {'id': wish.id, ..._described(wish.keys)},
      ]);
    } on MissingPluginException {
      // The app was built without the plug-in.
      return const {};
    }
    return {
      for (final wish in wishes)
        wish.id: AnywhereKey(_state(answers?[wish.id])),
    };
  }

  static Map<String, Object?> _described(SingleActivator keys) => {
    'key': switch (keys.trigger) {
      LogicalKeyboardKey.space => 'Space',
      final key => key.keyLabel,
    },
    'control': keys.control,
    'option': keys.alt,
    'shift': keys.shift,
    'command': keys.meta,
  };

  static AnywhereKeyState _state(Object? said) => switch (said) {
    'on' => AnywhereKeyState.on,
    'taken' => AnywhereKeyState.taken,
    _ => AnywhereKeyState.unusable,
  };

  Future<Object?> _heard(MethodCall call) async {
    final host = _host;
    switch ((call.method, call.arguments)) {
      case ('pressed', final String id):
        host?.pressed(id);
      case ('changed', {'id': final String id, 'said': final String said}):
        host?.changed(id, AnywhereKey(_state(said)));
    }
    return null;
  }

  @override
  Future<void> stop() async {
    _host = null;
    _channel.setMethodCallHandler(null);
    try {
      await _channel.invokeMethod<Object?>('set', const <Object?>[]);
    } on MissingPluginException {
      // Nothing was set.
    }
  }
}
