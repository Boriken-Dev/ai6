import 'dart:async';

import 'package:flutter/foundation.dart';

import 'notify.dart';

/// `ToastNotifier.Setting`: `NotificationSetting` values.
const toastEnabled = 0,
    toastOffForApp = 1,
    toastOffForUser = 2,
    toastOffByPolicy = 3,
    toastOffByManifest = 4;

/// Windows has no record of the app id: it has shown nothing for it yet (`get_Setting` answers `ERROR_NOT_FOUND`).
const toastSettingUnknown = -1;

/// The `Group` of every toast caney shows.
const toastGroup = 'caney';

/// A call of Windows that failed, with the code it answered.
final class ToastFailure implements Exception {
  const ToastFailure(this.call, this.code);

  final String call;

  /// An HRESULT, or a Win32 error code for the registry's calls.
  final int code;

  @override
  String toString() =>
      '$call failed with 0x${(code & 0xFFFFFFFF).toRadixString(16).padLeft(8, '0')}';
}

/// Windows' toasts, as the notifier needs them: one implementation over the Windows Runtime, a stand-in in tests. What fails throws a
/// [ToastFailure].
abstract interface class ToastSystem {
  /// Why this process cannot show a toast and hear its click, or null.
  String? get unavailable;

  /// `ToastNotifier.Setting` of [appId], or [toastSettingUnknown].
  int setting(String appId);

  /// Makes [appId] known to Windows (`HKCU\Software\Classes\AppUserModelId\<appId>`): its `DisplayName`, and its `IconUri` when
  /// [iconUri] is given. A name that is there already stays, and an icon as [keepsIcon] says.
  void register(String appId, {required String displayName, String? iconUri});

  /// Takes away what showing toasts for [appId] left: its toasts, its key and Windows' record of it.
  void unregister(String appId);

  /// Shows the toast [xml] under [tag] and [group]; [onActivated] is called on this isolate's thread when the person chooses it.
  Future<ShownToast> show(
    String appId, {
    required String tag,
    required String group,
    required String xml,
    required VoidCallback onActivated,
  });

  /// Takes the toast [tag] of [group] away from the screen and the notification centre.
  void remove(String appId, {required String tag, required String group});

  /// Restores the app's main window when it is minimized and brings it to the front.
  void bringToFront();
}

/// A toast shown: [release] lets go of it and stops hearing its click, and leaves it on the screen.
abstract interface class ShownToast {
  void release();
}

final _appIdText = RegExp(r'^[A-Za-z0-9._-]+$');
final _notIdText = RegExp(r'[^A-Za-z0-9._-]');

/// The application id Windows knows the app by: [appId] when given, else `caney.` and the letters, digits, dots, dashes and
/// underscores of [appName], at most 128 characters. It depends on the name alone, so it stays the same across runs, updates and
/// moves of the program, and the person's choice for it with it.
///
/// Throws an [ArgumentError] for an [appId] that is empty, longer than 128 characters or holds anything else.
String windowsAppId(String appName, String? appId) {
  if (appId != null) {
    if (appId.length > 128 || !_appIdText.hasMatch(appId)) {
      throw ArgumentError.value(
        appId,
        'appId',
        'On Windows an appId is 1 to 128 letters, digits, dots, dashes and underscores',
      );
    }
    return appId;
  }
  var name = appName.replaceAll(_notIdText, '');
  if (name.isEmpty) name = 'app';
  final id = 'caney.$name';
  return id.length > 128 ? id.substring(0, 128) : id;
}

final _absoluteWindowsPath = RegExp(r'^([A-Za-z]:\\|\\\\[^\\]+\\[^\\]+\\)');
final _controlText = RegExp(r'[\u0000-\u001f]');

/// [path] as Windows writes a path, its forward slashes made backslashes.
///
/// Throws an [ArgumentError] unless it is absolute (a drive's, or a share's `\\server\share\...`) and free of control characters.
String windowsIconPath(String path) {
  final written = path.replaceAll('/', r'\');
  if (!_absoluteWindowsPath.hasMatch(written) ||
      _controlText.hasMatch(written)) {
    throw ArgumentError.value(
      path,
      'appIcon',
      'On Windows an appIcon is the absolute path of an image',
    );
  }
  return written;
}

final _drivePath = RegExp(r'^[A-Za-z]:[\\/]');

/// Whether the `IconUri` found [there] stays: an empty one, and the path of a file on a drive that [exists] says is gone (the
/// program moved, an update has another folder), give way to the app's icon.
bool keepsIcon(String there, {required bool Function(String path) exists}) =>
    there.isNotEmpty && (!_drivePath.hasMatch(there) || exists(there));

/// The toast's `Tag`: [id] when it fits Windows' 64 characters, else a hash of it.
String toastTag(String id) {
  if (id.length <= 64) return id;
  // FNV-1a over the UTF-16 units, 64 bits, written as two 32-bit halves so it is exact on every platform.
  var high = 0xcbf29ce4, low = 0x84222325;
  for (final unit in id.codeUnits) {
    low ^= unit;
    // Multiplies by the FNV prime 0x100000001b3: low * 0x1b3, plus low << 40 and high * 0x1b3 into the high half.
    final lowProduct = low * 0x1b3;
    final carry = lowProduct ~/ 0x100000000;
    final newLow = lowProduct % 0x100000000;
    high = (high * 0x1b3 + (low << 8) + carry) % 0x100000000;
    low = newLow;
  }
  String hex(int half) => half.toRadixString(16).padLeft(8, '0');
  return '#${hex(high)}${hex(low)}';
}

/// [text] as XML character data: markup escaped, and what XML 1.0 cannot hold (control characters but tab, line feed and carriage
/// return, lone surrogates, U+FFFE and U+FFFF) as U+FFFD.
String _xmlText(String text) {
  final out = StringBuffer();
  final units = text.codeUnits;
  for (var at = 0; at < units.length; at++) {
    final unit = units[at];
    if (unit >= 0xD800 && unit <= 0xDBFF) {
      if (at + 1 < units.length &&
          units[at + 1] >= 0xDC00 &&
          units[at + 1] <= 0xDFFF) {
        out.writeCharCode(unit);
        out.writeCharCode(units[++at]);
      } else {
        out.write('\uFFFD');
      }
      continue;
    }
    if (unit >= 0xDC00 && unit <= 0xDFFF ||
        unit == 0xFFFE ||
        unit == 0xFFFF ||
        unit < 0x20 && unit != 0x9 && unit != 0xA && unit != 0xD) {
      out.write('\uFFFD');
      continue;
    }
    out.write(switch (unit) {
      0x26 => '&amp;',
      0x3C => '&lt;',
      0x3E => '&gt;',
      0x22 => '&quot;',
      0x27 => '&apos;',
      _ => String.fromCharCode(unit),
    });
  }
  return out.toString();
}

/// The toast of [notice]: its title and body as text, and silent as an audio element.
String toastXml(AppNotice notice) {
  final body = notice.body;
  return '<toast><visual><binding template="ToastGeneric">'
      '<text>${_xmlText(notice.title)}</text>'
      '${body == null ? '' : '<text>${_xmlText(body)}</text>'}'
      '</binding></visual>'
      '${notice.silent ? '<audio silent="true"/>' : ''}'
      '</toast>';
}

/// An [AppNotifier] over Windows' toasts.
final class WindowsNotifier implements AppNotifier {
  WindowsNotifier(
    this._system, {
    required this.appName,
    String? appId,
    String? appIcon,
  }) : appId = windowsAppId(appName, appId),
       appIcon = appIcon == null ? null : windowsIconPath(appIcon);

  final ToastSystem _system;
  final String appName;

  /// The path of the app's icon, written as the id's `IconUri`; null writes none.
  final String? appIcon;

  /// The application id the toasts are shown under.
  final String appId;

  late final _leave = _Leave(this);
  // The toasts on the screen, by id.
  final _screen = <String, _Entry>{};
  // The latest show asked for each id, until it is withdrawn.
  final _asked = <String, int>{};
  int _shows = 0;
  final _opened = StreamController<String>.broadcast();
  String? _problem;
  bool _disposed = false;
  // The [_forgotten] count of the id when this notifier registered it, or null.
  int? _registered;
  // Shows run one after another, so the latest for an id is the one left on the screen.
  Future<void> _queue = Future.value();

  // How many times each id was forgotten: a notifier that registered it before registers it again.
  static final _forgotten = <String, int>{};

  /// Takes away what showing notices left on the machine for the app named so.
  static void forgetWith(
    ToastSystem system, {
    required String appName,
    String? appId,
  }) {
    final id = windowsAppId(appName, appId);
    system.unregister(id);
    _forgotten[id] = (_forgotten[id] ?? 0) + 1;
  }

  ({NotifyLeave leave, String? problem}) _read() {
    final reason = _system.unavailable;
    if (reason != null) {
      return (leave: NotifyLeave.unavailable, problem: reason);
    }
    final int setting;
    try {
      setting = _system.setting(appId);
    } on ToastFailure catch (failure) {
      return (
        leave: NotifyLeave.unavailable,
        problem: 'Windows did not say whether notices may be shown: $failure.',
      );
    }
    final String off;
    switch (setting) {
      case toastEnabled || toastSettingUnknown:
        return (leave: NotifyLeave.given, problem: null);
      case toastOffForApp:
        off = 'Notices of this app are turned off in Windows\' settings.';
      case toastOffForUser:
        off = 'Notices are turned off for every app in Windows\' settings.';
      case toastOffByPolicy:
        off = 'A policy of the administrator turns notices off.';
      case toastOffByManifest:
        off = 'The app\'s manifest turns notices off.';
      default:
        off = 'Windows turns notices off (setting $setting).';
    }
    return (leave: NotifyLeave.refused, problem: off);
  }

  ({NotifyLeave leave, String? problem}) _readAndTell() {
    final read = _read();
    _leave.tell(read.leave);
    return read;
  }

  @override
  ValueListenable<NotifyLeave> get leave => _leave;

  @override
  Stream<String> get opened => _opened.stream;

  @override
  String? get lastProblem => _problem;

  @override
  Future<NotifyLeave> ask() async {
    final read = _readAndTell();
    _problem = read.problem;
    return read.leave;
  }

  @override
  Future<bool> show(AppNotice notice) {
    if (_disposed) return Future.value(false);
    final asked = ++_shows;
    _asked[notice.id] = asked;
    final done = _queue.then((_) => _show(notice, asked));
    _queue = done;
    return done;
  }

  Future<bool> _show(AppNotice notice, int asked) async {
    final id = notice.id;
    if (_disposed || _asked[id] != asked) return false;
    final read = _readAndTell();
    if (read.leave != NotifyLeave.given) {
      _problem = read.problem;
      return false;
    }
    final forgotten = _forgotten[appId] ?? 0;
    if (_registered != forgotten) {
      try {
        _system.register(appId, displayName: appName, iconUri: appIcon);
        _registered = forgotten;
      } on ToastFailure catch (failure) {
        _problem = 'The app id could not be registered: $failure.';
        return false;
      }
    }
    final tag = toastTag(id);
    final entry = _Entry();
    final ShownToast toast;
    try {
      toast = await _system.show(
        appId,
        tag: tag,
        group: toastGroup,
        xml: toastXml(notice),
        onActivated: () => _activated(id, entry),
      );
    } on ToastFailure catch (failure) {
      // A toast shown before for the id is still on the screen, and in [_screen].
      _problem = 'Windows would not show the notice: $failure.';
      return false;
    }
    entry.toast = toast;
    // The same tag replaced the earlier toast on the screen.
    _screen[id]?.letGo();
    _screen[id] = entry;
    if (_disposed || !_asked.containsKey(id)) {
      // Withdrawn while it was under way, or the notifier disposed.
      _screen.remove(id);
      _system.remove(appId, tag: tag, group: toastGroup);
      entry.letGo();
      return false;
    }
    // A click that came as the show ended, before the toast was in [_screen], is given now.
    if (entry.clicked) _activated(id, entry);
    // A later show for the id replaces it in its turn.
    if (_asked[id] != asked) return false;
    _problem = null;
    return true;
  }

  void _activated(String id, _Entry entry) {
    if (_disposed || entry.released) return;
    if (!identical(_screen[id], entry)) {
      // Clicked before the show gave the toast back: it is given once the toast is on the screen.
      if (entry.toast == null) entry.clicked = true;
      return;
    }
    // Windows takes a clicked toast away itself; one activated otherwise would stay with nobody to take it away.
    _screen.remove(id);
    _system.remove(appId, tag: toastTag(id), group: toastGroup);
    entry.letGo();
    _system.bringToFront();
    _opened.add(id);
  }

  @override
  void withdraw(String id) {
    // One still under way is taken away when it ends.
    _asked.remove(id);
    final entry = _screen.remove(id);
    if (entry == null) return;
    _system.remove(appId, tag: toastTag(id), group: toastGroup);
    entry.letGo();
  }

  @override
  void dispose() {
    if (_disposed) return;
    _disposed = true;
    for (final id in _screen.keys.toList()) {
      withdraw(id);
    }
    _asked.clear();
    _opened.close();
  }
}

final class _Entry {
  ShownToast? toast;
  bool released = false;
  bool clicked = false;

  void letGo() {
    if (released) return;
    released = true;
    toast?.release();
  }
}

/// [WindowsNotifier.leave]: the setting as it is when read. Windows tells no change, so listeners are told when an `ask` or a
/// `show` finds one.
final class _Leave extends ChangeNotifier
    implements ValueListenable<NotifyLeave> {
  _Leave(this._notifier);

  final WindowsNotifier _notifier;
  NotifyLeave? _last;

  @override
  NotifyLeave get value => _notifier._read().leave;

  void tell(NotifyLeave now) {
    final before = _last;
    _last = now;
    if (before != null && before != now) notifyListeners();
  }
}
