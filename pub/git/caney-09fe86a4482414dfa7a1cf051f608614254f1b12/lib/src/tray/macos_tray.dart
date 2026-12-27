import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import 'tray.dart';
import 'tray_system.dart';

/// The menu bar of macOS, through caney's plug-in (`macos/caney/Sources/caney/CaneyTray.swift`) over the `caney/tray` channel.
final class MacTray implements TraySystem {
  static const _channel = MethodChannel('caney/tray');

  // The menu bar's own size in points, at both of the scales there are.
  static const _sizes = [18, 36];

  late final TrayHost _host;
  late final _painter = TrayPainter(_painted);
  bool _there = false, _started = false, _sent = false;
  Map<String, Object?>? _shown;

  @override
  Future<TrayState> start(TrayHost host, TrayLook look) async {
    _host = host;
    _channel.setMethodCallHandler(_heard);
    _there = true;
    await _painter.paint(look, _sizes, Brightness.light);
    _started = true;
    // The painter failed, which is reported: the next look may do.
    return _shown == null || !_there ? TrayState.noTray : _show();
  }

  Future<TrayState> _show() async {
    _sent = true;
    try {
      await _channel.invokeMethod<Object?>('show', {
        ..._shown!,
        'opens': _host.opens,
      });
      return TrayState.shown;
    } on MissingPluginException {
      debugPrint(
        'caney: no icon in the menu bar: this app was built without caney\'s macOS plug-in.',
      );
      return TrayState.notHere;
    }
  }

  void _painted(TrayLook look, List<TrayPicture> pictures) {
    _shown = {
      'tooltip': look.tooltip,
      'pictures': [
        for (final (:size, :pixels) in pictures)
          {'size': size, 'pixels': pixels},
      ],
    };
    if (!_there || !_started) return;
    unawaited(_sent ? _call('look', _shown) : _show().then(_host.changed));
  }

  Future<void> _call(String method, [Object? arguments]) async {
    try {
      await _channel.invokeMethod<Object?>(method, arguments);
    } on MissingPluginException {
      // Said as the icon was to be shown.
    }
  }

  Future<Object?> _heard(MethodCall call) async {
    if (!_there) return null;
    switch (call.method) {
      case 'opened':
        _host.opened();
      case 'menu':
        return [for (final line in _host.menu()) _line(line)];
      case 'chosen':
        _host.chosen(call.arguments as int);
    }
    return null;
  }

  static Map<String, Object?> _line(TrayLine line) => {
    'id': line.id,
    'label': line.label,
    'divider': line.divider,
    'enabled': line.enabled,
    'checked': line.checked,
    'children': line.children?.map(_line).toList(),
  };

  @override
  void update(TrayLook look) =>
      unawaited(_painter.paint(look, _sizes, Brightness.light));

  @override
  Future<void> stop() async {
    _there = false;
    _channel.setMethodCallHandler(null);
    await _call('remove');
  }

  // The icon goes with the process.
  @override
  void stopAtOnce() {}
}
