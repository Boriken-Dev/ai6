import 'dart:async';
import 'dart:ui' show PlatformDispatcher;

import 'package:flutter/services.dart';

import '../files/macos_plugin.dart' show macWindowOfView;
import '../main_view.dart';
import '../windows/app_life.dart';
import 'macos_notifier.dart';

// caney's macOS plug-in (`macos/caney/Sources/caney/CaneyNotices.swift`) over the `caney/notices` channel. The plug-in calls back on
// the same channel (`clicked`, `settings`); after a hot restart its calls reach the handler of the isolate running then, and none
// when it has set none.

const _channel = MethodChannel('caney/notices');

const _noPlugin =
    'This app was built without caney\'s macOS plug-in, which shows the notices.';

/// [MacNoticeCentre] over caney's macOS plug-in. Every notifier of the isolate shares it: one handler hears the plug-in.
final class MacPluginNotices implements MacNoticeCentre {
  factory MacPluginNotices() => _instance ??= MacPluginNotices._();

  MacPluginNotices._();

  static MacPluginNotices? _instance;

  final _listeners = <MacNoticeListener>[];

  @override
  void listen(MacNoticeListener listener) {
    if (_listeners.isEmpty) _channel.setMethodCallHandler(_heard);
    _listeners.add(listener);
  }

  @override
  void unlisten(MacNoticeListener listener) {
    _listeners.remove(listener);
    if (_listeners.isEmpty) _channel.setMethodCallHandler(null);
  }

  Future<Object?> _heard(MethodCall call) async {
    final arguments = (call.arguments as Map<Object?, Object?>?) ?? const {};
    switch (call.method) {
      case 'clicked':
        final id = arguments['id']! as String;
        for (final listener in _listeners.toList()) {
          listener.clicked(id);
        }
      case 'settings':
        final settings = _settingsOf(arguments);
        for (final listener in _listeners.toList()) {
          listener.changed(settings);
        }
    }
    return null;
  }

  static MacNoticeSettings _settingsOf(Map<Object?, Object?> answer) {
    if (answer['unavailable'] case final String reason) {
      return MacNoticeSettings.unavailable(reason);
    }
    return MacNoticeSettings(
      status: answer['status']! as int,
      alerts: answer['alerts']! as int,
      style: answer['style']! as int,
    );
  }

  Future<Map<Object?, Object?>?> _call(
    String method, [
    Object? arguments,
  ]) async {
    try {
      return await _channel.invokeMethod<Map<Object?, Object?>>(
        method,
        arguments,
      );
    } on MissingPluginException {
      return null;
    }
  }

  @override
  Future<MacNoticeSettings> settings() async {
    final answer = await _call('settings');
    return answer == null
        ? const MacNoticeSettings.unavailable(_noPlugin)
        : _settingsOf(answer);
  }

  @override
  Future<MacNoticeSettings> ask() async {
    final answer = await _call('ask');
    if (answer == null) return const MacNoticeSettings.unavailable(_noPlugin);
    if (answer['failed'] case final String failure) {
      throw MacNoticeFailure(failure);
    }
    return _settingsOf(answer);
  }

  @override
  Future<void> show(
    String id, {
    required String title,
    String? body,
    required bool silent,
  }) async {
    try {
      await _channel.invokeMethod<void>('show', {
        'id': id,
        'title': title,
        'body': body,
        'silent': silent,
      });
    } on MissingPluginException {
      throw const MacNoticeFailure(_noPlugin);
    } on PlatformException catch (failure) {
      throw MacNoticeFailure(failure.message ?? failure.code);
    }
  }

  @override
  void remove(String id) => unawaited(_call('remove', {'id': id}));

  @override
  Future<void> forget() => _call('forget');

  @override
  Future<void> bringToFront() async {
    if (appLife.main case final main?) {
      await main.raise();
      return;
    }
    final window = _mainWindow();
    if (window == 0) {
      throw const MacNoticeFailure(
        'The app has no window of Flutter\'s to bring forward.',
      );
    }
    await _channel.invokeMethod<void>('front', {'window': window});
  }
}

// The main window: the one the app made in Dart, else, of the views with a window, the one with the lowest id (the runner's own,
// view 0, where it made one).
int _mainWindow() {
  final views = [
    ?dartMainView,
    ...[for (final view in PlatformDispatcher.instance.views) view.viewId]
      ..sort(),
  ];
  for (final view in views) {
    final window = macWindowOfView(view);
    if (window != 0) return window;
  }
  return 0;
}
