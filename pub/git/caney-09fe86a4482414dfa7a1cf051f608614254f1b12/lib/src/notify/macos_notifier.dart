import 'dart:async';

import 'package:flutter/foundation.dart';

import 'notify.dart';

/// `UNAuthorizationStatus`.
const macNotDetermined = 0,
    macDenied = 1,
    macAuthorized = 2,
    macProvisional = 3,
    macEphemeral = 4;

/// `UNNotificationSetting`, the alerts of the app.
const macAlertsNotSupported = 0, macAlertsDisabled = 1, macAlertsEnabled = 2;

/// `UNAlertStyle`.
const macStyleNone = 0, macStyleBanner = 1, macStyleAlert = 2;

/// What `getNotificationSettings` answered, or why the centre cannot be used.
@immutable
final class MacNoticeSettings {
  const MacNoticeSettings({
    required this.status,
    this.alerts = macAlertsEnabled,
    this.style = macStyleBanner,
  }) : unavailable = null;

  /// The centre cannot be used, for [reason]: no plug-in, or no bundle with an identifier.
  const MacNoticeSettings.unavailable(String reason)
    : unavailable = reason,
      status = macNotDetermined,
      alerts = macAlertsNotSupported,
      style = macStyleNone;

  /// A `mac` status value.
  final int status;

  /// A `macAlerts` value.
  final int alerts;

  /// A `macStyle` value.
  final int style;

  /// Why there is no centre, or null.
  final String? unavailable;

  @override
  bool operator ==(Object other) =>
      other is MacNoticeSettings &&
      other.status == status &&
      other.alerts == alerts &&
      other.style == style &&
      other.unavailable == unavailable;

  @override
  int get hashCode => Object.hash(status, alerts, style, unavailable);

  @override
  String toString() =>
      unavailable ?? 'status $status, alerts $alerts, style $style';
}

/// A call of the centre that failed, in macOS' words.
final class MacNoticeFailure implements Exception {
  const MacNoticeFailure(this.message);

  final String message;

  @override
  String toString() => message;
}

/// What the centre tells a notifier: a notice of caney's chosen, and the settings read as the app became active.
abstract interface class MacNoticeListener {
  /// The person chose the notice [id] (not a dismissal).
  void clicked(String id);

  void changed(MacNoticeSettings settings);
}

/// `UNUserNotificationCenter`, as the notifier needs it: caney's macOS plug-in in an app, a stand-in in tests.
abstract interface class MacNoticeCentre {
  void listen(MacNoticeListener listener);

  void unlisten(MacNoticeListener listener);

  /// Reads the settings; puts no question.
  Future<MacNoticeSettings> settings();

  /// Puts the question for alerts and sounds when the person was not asked, then reads the settings. Throws a [MacNoticeFailure]
  /// when macOS would not put it.
  Future<MacNoticeSettings> ask();

  /// Shows the notice [id], replacing one shown with that id. Throws a [MacNoticeFailure] when macOS would not.
  Future<void> show(
    String id, {
    required String title,
    String? body,
    required bool silent,
  });

  /// Takes the notice [id] away, pending or delivered.
  void remove(String id);

  /// Takes away every notice of caney's that is pending or delivered, whichever run showed it.
  Future<void> forget();

  /// Brings the app's main window forward; throws when there is none.
  Future<void> bringToFront();
}

/// The leave the settings give, and the problem when it is not given.
({NotifyLeave leave, String? problem}) macLeaveOf(MacNoticeSettings settings) {
  if (settings.unavailable case final reason?) {
    return (leave: NotifyLeave.unavailable, problem: reason);
  }
  switch (settings.status) {
    case macNotDetermined:
      return (leave: NotifyLeave.notAsked, problem: null);
    case macDenied:
      return (
        leave: NotifyLeave.refused,
        problem: 'Notices of this app are turned off in System Settings.',
      );
    case macProvisional || macEphemeral:
      return (leave: NotifyLeave.given, problem: null);
    case macAuthorized:
      if (settings.alerts == macAlertsDisabled) {
        return (
          leave: NotifyLeave.refused,
          problem: 'Notices of this app are allowed, but its alerts are turned off in System Settings.',
        );
      }
      if (settings.style == macStyleNone) {
        return (
          leave: NotifyLeave.refused,
          problem: 'Notices of this app are allowed, but their alert style is None in System Settings.',
        );
      }
      return (leave: NotifyLeave.given, problem: null);
    default:
      return (
        leave: NotifyLeave.unavailable,
        problem:
            'macOS answered an authorization status caney does not know (${settings.status}).',
      );
  }
}

/// An [AppNotifier] over `UNUserNotificationCenter`.
///
/// [leave] is the centre's last answer: `notAsked` until the first has come (the first read starts it), and its listeners are told
/// when an answer differs, which the centre gives at each [ask] and [show] and as the app becomes active.
final class MacNotifier implements AppNotifier, MacNoticeListener {
  MacNotifier(this._centre);

  final MacNoticeCentre _centre;

  late final _leave = _Leave(this);
  // The notices shown and not withdrawn, by id.
  final _screen = <String>{};
  // The latest notices withdrawn while they were shown. macOS brings the app forward for a click, and a window attended withdraws
  // the notices: the click itself may be told after that.
  final _withdrawn = <String>{};
  static const _withdrawnKept = 64;
  // The latest show asked for each id, until it is withdrawn.
  final _asked = <String, int>{};
  int _shows = 0;
  final _opened = StreamController<String>.broadcast();
  String? _problem;
  bool _disposed = false;
  bool _listening = false;
  MacNoticeSettings? _known;
  bool _reading = false;
  // Shows run one after another, so the latest for an id is the one left.
  Future<void> _queue = Future.value();

  /// Takes away every notice of caney's that the centre holds. The person's choice for the app is macOS', and stays.
  static void forgetWith(MacNoticeCentre centre) => unawaited(centre.forget());

  void _use() {
    if (_listening || _disposed) return;
    _listening = true;
    _centre.listen(this);
  }

  NotifyLeave _apply(MacNoticeSettings settings) {
    _known = settings;
    final leave = macLeaveOf(settings).leave;
    _leave.tell(leave);
    return leave;
  }

  NotifyLeave _value() {
    final known = _known;
    if (known != null) return macLeaveOf(known).leave;
    if (!_reading && !_disposed) {
      _reading = true;
      _use();
      unawaited(
        _centre.settings().then((settings) {
          if (!_disposed && _known == null) _apply(settings);
        }),
      );
    }
    return NotifyLeave.notAsked;
  }

  @override
  ValueListenable<NotifyLeave> get leave => _leave;

  @override
  Stream<String> get opened => _opened.stream;

  @override
  String? get lastProblem => _problem;

  @override
  Future<NotifyLeave> ask() async {
    if (_disposed) return _value();
    _use();
    final MacNoticeSettings settings;
    try {
      settings = await _centre.ask();
    } on MacNoticeFailure catch (failure) {
      _problem = 'macOS would not ask the person: $failure.';
      return _apply(MacNoticeSettings.unavailable(_problem!));
    }
    _problem = macLeaveOf(settings).problem;
    return _apply(settings);
  }

  @override
  Future<bool> show(AppNotice notice) {
    if (_disposed) return Future.value(false);
    _use();
    final asked = ++_shows;
    _asked[notice.id] = asked;
    final done = _queue.then((_) => _show(notice, asked));
    _queue = done;
    return done;
  }

  Future<bool> _show(AppNotice notice, int asked) async {
    final id = notice.id;
    if (_disposed || _asked[id] != asked) return false;
    final settings = await _centre.settings();
    if (_disposed) return false;
    final read = macLeaveOf(settings);
    _apply(settings);
    if (read.leave != NotifyLeave.given) {
      _problem = read.leave == NotifyLeave.notAsked
          ? 'The person has not been asked: call ask from the click that starts the long job.'
          : read.problem;
      return false;
    }
    if (_asked[id] != asked) return false;
    try {
      await _centre.show(
        id,
        title: notice.title,
        body: notice.body,
        silent: notice.silent,
      );
    } on MacNoticeFailure catch (failure) {
      // One shown before for the id is still there, and in [_screen].
      _problem = 'macOS would not show the notice: $failure.';
      return false;
    }
    if (_disposed || !_asked.containsKey(id)) {
      // Withdrawn while it was under way, or the notifier disposed.
      _screen.remove(id);
      _centre.remove(id);
      return false;
    }
    _screen.add(id);
    // A later show for the id replaces it in its turn.
    if (_asked[id] != asked) return false;
    _problem = null;
    return true;
  }

  @override
  void clicked(String id) {
    // A notice of an earlier run, or of an isolate before a hot restart, is not this notifier's.
    if (_disposed) return;
    final shown = _screen.remove(id);
    if (!_withdrawn.remove(id) && !shown) return;
    _asked.remove(id);
    _centre.remove(id);
    unawaited(_bringForwardAndTell(id));
  }

  Future<void> _bringForwardAndTell(String id) async {
    try {
      await _centre.bringToFront();
    } on Object {
      // The id is given whether or not the window came forward.
    }
    if (!_opened.isClosed) _opened.add(id);
  }

  @override
  void changed(MacNoticeSettings settings) {
    if (!_disposed) _apply(settings);
  }

  @override
  void withdraw(String id) {
    // One still under way is taken away when it ends.
    _asked.remove(id);
    if (!_screen.remove(id)) return;
    _centre.remove(id);
    _withdrawn
      ..remove(id)
      ..add(id);
    if (_withdrawn.length > _withdrawnKept) _withdrawn.remove(_withdrawn.first);
  }

  @override
  void dispose() {
    if (_disposed) return;
    for (final id in _screen.toList()) {
      withdraw(id);
    }
    _disposed = true;
    _asked.clear();
    if (_listening) _centre.unlisten(this);
    _opened.close();
  }
}

final class _Leave extends ChangeNotifier
    implements ValueListenable<NotifyLeave> {
  _Leave(this._notifier);

  final MacNotifier _notifier;
  NotifyLeave _last = NotifyLeave.notAsked;

  @override
  NotifyLeave get value => _notifier._value();

  void tell(NotifyLeave now) {
    final before = _last;
    _last = now;
    if (before != now) notifyListeners();
  }
}
