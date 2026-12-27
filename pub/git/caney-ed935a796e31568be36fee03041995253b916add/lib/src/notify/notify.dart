import 'dart:async';

import 'package:flutter/foundation.dart';

import 'platform_stub.dart'
    if (dart.library.js_interop) 'platform_web.dart'
    if (dart.library.io) 'platform_io.dart'
    as platform;

/// What the person has allowed.
enum NotifyLeave {
  /// Notices may be shown.
  given,

  /// The person was not asked yet: [AppNotifier.ask] asks.
  notAsked,

  /// The person said no, and only they can change it.
  refused,

  /// This platform or page has no way to show a notice.
  unavailable,
}

/// One notice. The words are the app's: a lock screen shows them, so they hold no path, command or content nobody asked to show.
@immutable
final class AppNotice {
  const AppNotice({
    required this.id,
    required this.title,
    this.body,
    this.silent = false,
  });

  /// Names the notice: showing another with the same id replaces the one shown, and [AppNotifier.opened] gives it.
  final String id;
  final String title;
  final String? body;

  /// Asks for no sound where the platform has one.
  final bool silent;

  @override
  bool operator ==(Object other) =>
      other is AppNotice &&
      other.id == id &&
      other.title == title &&
      other.body == body &&
      other.silent == silent;

  @override
  int get hashCode => Object.hash(id, title, body, silent);
}

/// Shows notices outside the app's windows. Creating one asks for nothing and registers nothing: that starts with [ask] or [show].
abstract interface class AppNotifier {
  /// This platform's notifier. [appName] and [appId] name the app to the platform; the web uses them to keep its notices apart
  /// from those of other code on the same origin.
  ///
  /// On Windows [appId] is the application id the toasts are shown under, 1 to 128 letters, digits, dots, dashes and underscores
  /// (an [ArgumentError] otherwise); without one it is `caney.` and those characters of [appName]. [appName] is the name Windows
  /// shows over the toast. On macOS neither is used: the notification centre knows the app by its bundle identifier.
  ///
  /// [appIcon] is, on Windows, the absolute path of the image Windows shows beside the app's name on its toasts and in its
  /// settings, written as the id's `IconUri` at the first [show] unless one is there whose file still is; an [ArgumentError] for a
  /// path that is not absolute. Every other platform leaves it unused.
  factory AppNotifier({
    required String appName,
    String? appId,
    String? appIcon,
  }) => platform.createAppNotifier(
    appName: appName,
    appId: appId,
    appIcon: appIcon,
  );

  /// Takes away what showing notices left on the machine for the app so named: on Windows its toasts, the key
  /// `HKEY_CURRENT_USER\Software\Classes\AppUserModelId\<id>` and Windows' own record of the id, with the person's choice for it
  /// (`...\CurrentVersion\Notifications\Settings\<id>`); on macOS every notice of caney's that the notification centre holds,
  /// pending or delivered (the person's choice for the app is macOS', and stays). Nothing elsewhere. For an uninstaller or a setting
  /// that turns notices off for good; a notifier that shows again registers again. Throws an [Exception] naming the call and its code
  /// where Windows refuses.
  static void forget({required String appName, String? appId}) =>
      platform.forgetNotices(appName: appName, appId: appId);

  /// What the person has allowed, read when asked. It tells its listeners when that changes, also when the person changes it in
  /// the browser's settings where the browser says so; listening is what starts the browser's watch.
  ValueListenable<NotifyLeave> get leave;

  /// Asks the person, when they have not been. On the web this must run in the person's click (Firefox and Safari refuse it
  /// otherwise): put it in the button that starts the long job, not at the app's start. Answers what [leave] is then.
  Future<NotifyLeave> ask();

  /// Shows [notice]; false when it was not shown, and [leave] or [lastProblem] says why. A page that is closed shows nothing.
  Future<bool> show(AppNotice notice);

  /// Takes the notice [id] away; an id that is not shown is nothing.
  void withdraw(String id);

  /// The id of a notice the person chose, once each, after the app's main window was brought to the front.
  Stream<String> get opened;

  /// Why the last [ask] or [show] failed, in a sentence; null after one that did not.
  String? get lastProblem;

  /// Withdraws what it shows and lets go of what it listens to. Afterwards it shows nothing.
  void dispose();
}

/// Shows a notice only while no window of the app is attended, and withdraws what it showed when one is.
final class NotifyWhenAway {
  NotifyWhenAway({required this.notifier, required this.attended});

  final AppNotifier notifier;

  /// `AppWindows.attended`: the page and every window of it.
  final ValueListenable<bool> attended;

  // The ids a `show` was asked for since the last attention, shown or not: one that failed to replace a notice leaves that notice.
  final _shown = <String>{};
  bool _listening = false;
  bool _disposed = false;
  // Counts the times a window was attended: a `show` that began before one ends without leaving its notice.
  int _attentions = 0;

  /// Shows [notice] when no window is attended; false when one is, or when the notifier did not show it.
  Future<bool> show(AppNotice notice) async {
    if (_disposed || attended.value) return false;
    if (!_listening) {
      _listening = true;
      attended.addListener(_changed);
    }
    final attentions = _attentions;
    _shown.add(notice.id);
    final shown = await notifier.show(notice);
    if (_disposed || attentions != _attentions) {
      // An id asked for again since then is the newer show's.
      if (!_shown.contains(notice.id)) notifier.withdraw(notice.id);
      return false;
    }
    return shown;
  }

  void _changed() {
    if (!attended.value) return;
    _attentions++;
    _withdrawAll();
  }

  void _withdrawAll() {
    for (final id in _shown) {
      notifier.withdraw(id);
    }
    _shown.clear();
  }

  /// Withdraws what it showed and stops listening to [attended]. It does not dispose [notifier].
  void dispose() {
    if (_disposed) return;
    _disposed = true;
    if (_listening) attended.removeListener(_changed);
    _listening = false;
    _withdrawAll();
  }
}
