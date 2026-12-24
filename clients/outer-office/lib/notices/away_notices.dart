import 'dart:async';

import 'package:caney/notify.dart';
import 'package:flutter/foundation.dart';

import '../app_name.dart';
import 'app_icon_stub.dart' if (dart.library.io) 'app_icon_io.dart';

/// What the notices are about, as the app already knows it.
abstract interface class AwayFacts implements Listenable {
  /// The signed-in person; null when nobody is.
  String? get noticePerson;

  /// The person's choice (`[oo.notices] approvals`): a step waits for their approval.
  bool get noticeApprovals;

  /// The person's choice (`[oo.notices] answers`): Moneypenny has answered.
  bool get noticeAnswers;

  /// The requests that wait for this person's approval now.
  Set<String> get approvalsWaiting;
}

/// What a click on a notice opens.
sealed class AwayTarget {
  const AwayTarget();
}

/// The list of requests that wait for approval.
final class ApprovalsTarget extends AwayTarget {
  const ApprovalsTarget();
}

/// Moneypenny's conversation [id].
final class ConversationTarget extends AwayTarget {
  const ConversationTarget(this.id);

  final String id;
}

/// Tells the person, outside the window, that a step waits for their approval or that Moneypenny
/// has answered, while no window of the app is looked at.
///
/// A notice says the kind and the count and nothing a person wrote or an Operation is called: a
/// locked or shared screen draws it. There is at most one of each kind, replaced as the count
/// changes, withdrawn when a window is looked at again, when what it is about is settled, when its
/// kind is turned off and when the person signs out. Nothing is asked of the browser or Windows
/// here: [ask] is called from the click that turns a kind on.
///
/// Two tabs of one browser each show their own notice under one tag, so the browser keeps the
/// later one; a tab the person is looking at does not withdraw the notice of a tab they are not,
/// because a page cannot see another's attention.
class AwayNotices {
  AwayNotices(this.facts, {AppNotifier Function()? notifier})
    : _makeNotifier = notifier ?? (() => platformNotifier()) {
    facts.addListener(_changed);
  }

  /// Makes this platform's notifier. A test sets another.
  static AppNotifier Function() platformNotifier = () =>
      AppNotifier(appName: ooAppName, appId: ooAppId, appIcon: appIconPath());

  final AwayFacts facts;
  final AppNotifier Function() _makeNotifier;
  AppNotifier? _notifier;
  NotifyWhenAway? _when;
  StreamSubscription<String>? _clicks;
  ValueListenable<bool>? _attended;
  bool _disposed = false;

  final _targets = StreamController<AwayTarget>.broadcast(sync: true);

  /// What the person's clicks on notices open, once each.
  Stream<AwayTarget> get targets => _targets.stream;

  String? _person;
  // The ids of the notices shown and not withdrawn: a click names one of them or nothing.
  final _shown = <String>{};
  // Those of [_shown] when the person came back. A click brings the window up, and whether the
  // window or the click is told first is the platform's: the click still names what it was on.
  Set<String> _left = {};
  // Approvals announced to a person who was away, and the count the notice shows.
  Set<String> _seen = {};
  int? _shownApprovals;
  int _answers = 0;
  String? _conversation;

  static String _approvalsId(String person) => 'approvals:$person';
  static String _answersId(String person) => 'answers:$person';

  AppNotifier _ensure() {
    if (_disposed) throw StateError('The notices are closed.');
    final made = _notifier;
    if (made != null) return made;
    final notifier = _notifier = _makeNotifier();
    _clicks = notifier.opened.listen(_clicked);
    _bind();
    return notifier;
  }

  /// A window is attended when [attended] is true (`AppWindows.attended`).
  void attach(ValueListenable<bool> attended) {
    if (identical(_attended, attended)) return;
    _attended?.removeListener(_attention);
    _attended = attended..addListener(_attention);
    _when?.dispose();
    _when = null;
    _bind();
    _changed();
  }

  void _bind() {
    final notifier = _notifier;
    final attended = _attended;
    if (notifier == null || attended == null || _when != null) return;
    _when = NotifyWhenAway(notifier: notifier, attended: attended);
  }

  /// What the person has allowed on this device. Reading it asks nothing.
  NotifyLeave get leave => _ensure().leave.value;

  /// Tells when what the person has allowed changes.
  ValueListenable<NotifyLeave> get leaveListenable => _ensure().leave;

  /// Why the last [ask] or show failed, in a sentence.
  String? get problem => _notifier?.lastProblem;

  /// Asks this device to allow notices, when it has not been asked. Call it in the click that turns
  /// a kind on, before anything is awaited.
  Future<NotifyLeave> ask() => _ensure().ask();

  bool get _away => _attended != null && !_attended!.value;

  void _attention() {
    if (_attended!.value) {
      // The person is back: what was shown is withdrawn (by the notifier), and what waits is seen.
      _left = {..._shown};
      _shown.clear();
      _shownApprovals = null;
      _answers = 0;
      _seen = {...facts.approvalsWaiting};
    } else {
      _left = {};
      _changed();
    }
  }

  void _changed() {
    if (_disposed) return;
    final person = facts.noticePerson;
    if (person != _person) {
      _withdrawAll();
      _person = person;
      _seen = {...facts.approvalsWaiting};
      _answers = 0;
      _conversation = null;
    }
    if (person == null) return;
    if (!facts.noticeApprovals) {
      _withdraw(_approvalsId(person));
      _shownApprovals = null;
    }
    if (!facts.noticeAnswers) {
      _withdraw(_answersId(person));
      _answers = 0;
    }
    if (facts.noticeApprovals) _approvals(person);
  }

  void _approvals(String person) {
    final waiting = facts.approvalsWaiting;
    final id = _approvalsId(person);
    if (waiting.isEmpty) {
      _withdraw(id);
      _shownApprovals = null;
      _seen = {};
      return;
    }
    _seen = {..._seen.intersection(waiting)};
    if (!_away) return;
    final fresh = waiting.difference(_seen).isNotEmpty;
    final changed =
        _shownApprovals != null && _shownApprovals != waiting.length;
    if (!fresh && !changed) return;
    _seen = {...waiting};
    unawaited(_show(id, _approvalsTitle(waiting.length), waiting.length));
  }

  static String _approvalsTitle(int count) => count == 1
      ? 'A step waits for your approval'
      : '$count steps wait for your approval';

  static String _answersTitle(int count) => count == 1
      ? 'Moneypenny has answered'
      : 'Moneypenny has answered $count times';

  Future<void> _show(String id, String title, int count) async {
    if (_disposed || _attended == null) return;
    final person = _person;
    final notifier = _ensure();
    final when = _when!;
    if (notifier.leave.value != NotifyLeave.given) return;
    _shown.add(id);
    final shown = await when.show(AppNotice(id: id, title: title));
    if (_disposed || person != _person) return;
    if (!shown) {
      _shown.remove(id);
      return;
    }
    if (id == _approvalsId(person!)) _shownApprovals = count;
  }

  void _withdraw(String id) {
    _left.remove(id);
    if (_shown.remove(id)) _notifier?.withdraw(id);
  }

  void _withdrawAll() {
    final person = _person;
    if (person != null) {
      _notifier?.withdraw(_approvalsId(person));
      _notifier?.withdraw(_answersId(person));
    }
    _shown.clear();
    _left = {};
    _shownApprovals = null;
  }

  /// Moneypenny answered in conversation [conversation].
  void answered(String? conversation) {
    final person = facts.noticePerson;
    if (_disposed || person == null || !facts.noticeAnswers) return;
    if (!_away) return;
    _conversation = conversation;
    _answers++;
    unawaited(_show(_answersId(person), _answersTitle(_answers), _answers));
  }

  /// Follows [controller]'s conversation: an answer ends a turn in which Moneypenny wrote.
  void Function() watch(
    Listenable controller, {
    required bool Function() busy,
    required int Function() entries,
    required bool Function(int since) wrote,
    required String? Function() conversation,
  }) {
    var was = busy();
    var since = entries();
    void listener() {
      final now = busy();
      if (!was && now) since = entries();
      if (was && !now && wrote(since)) answered(conversation());
      was = now;
    }

    controller.addListener(listener);
    return () => controller.removeListener(listener);
  }

  void _clicked(String id) {
    final person = facts.noticePerson;
    if (person == null || !(_shown.contains(id) || _left.remove(id))) return;
    if (id == _approvalsId(person)) {
      _targets.add(const ApprovalsTarget());
    } else if (id == _answersId(person)) {
      final conversation = _conversation;
      if (conversation != null) _targets.add(ConversationTarget(conversation));
    }
  }

  void dispose() {
    if (_disposed) return;
    _withdrawAll();
    _disposed = true;
    facts.removeListener(_changed);
    _attended?.removeListener(_attention);
    unawaited(_clicks?.cancel());
    _when?.dispose();
    _notifier?.dispose();
    unawaited(_targets.close());
  }
}
