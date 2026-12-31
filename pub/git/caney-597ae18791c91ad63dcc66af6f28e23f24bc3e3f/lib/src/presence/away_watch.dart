import 'dart:async';

import '../timers/clock_timer.dart';
import 'app_touches.dart';
import 'away_rule.dart';
import 'person_here.dart';
import 'steady_time.dart';

/// Brings an [AwayRule] what a [PersonHere] and the app's own [AppTouches] say, and asks when an answer could matter.
final class AwayWatch {
  AwayWatch({
    required this.person,
    required this.touches,
    required Duration? after,
    required void Function(AwayReason reason) onAway,
    required void Function() onBack,
  }) {
    _rule = AwayRule(
      onAway: (reason) => _say(() => onAway(reason)),
      onBack: () => _say(onBack),
    )..after = _checked(after);
    _unheard = touches.listen(_touched);
    _events = person.events.listen(_told);
    unawaited(_ask());
  }

  /// How often a computer that was left is asked whether it was touched, and how soon one that did not answer is asked again at first.
  static const look = Duration(seconds: 5);

  /// The least time without a touch that can be told from a pause of someone at work.
  static const least = Duration(seconds: 5);

  /// How long an answer is waited for before the question is asked again.
  static const patience = Duration(seconds: 30);

  final PersonHere person;
  final AppTouches touches;

  late final AwayRule _rule;
  late final StreamSubscription<PersonEvent> _events;
  late final void Function() _unheard;
  final _time = SteadyTime();

  // The last that was known: one failed answer does not change what the system can tell.
  IdleReach _reach = IdleReach.none;
  ClockTimer? _timer;
  // A question counts as failed until it is answered.
  int _failed = 0;
  // An answer to an earlier question is dropped.
  int _question = 0;
  // When the question was asked that has no answer yet.
  Duration? _open;
  bool _said = false, _ended = false;

  static Duration? _checked(Duration? after) {
    assert(
      after == null || after >= least,
      'WhenAway.after is 5 seconds at least: less is a pause, not an absence.',
    );
    return after;
  }

  set after(Duration? value) {
    if (value == _rule.after) return;
    _rule.after = _checked(value);
    unawaited(_ask());
  }

  /// The app's window was left or come back to. After a sleep that is heard before the timer runs.
  void moved({required bool resumed}) {
    _stood();
    if (resumed) unawaited(_ask());
  }

  void end() {
    _ended = true;
    _question++;
    _timer?.cancel();
    _unheard();
    unawaited(_events.cancel());
  }

  void _say(void Function() what) {
    _said = true;
    _failed = 0;
    if (_ended) return;
    contained(what, 'while telling that the person left or came back');
  }

  void _stood() {
    final timer = _timer;
    if (timer == null || _reach == IdleReach.none) return;
    final now = _time.now;
    _rule.stood(now - timeOfDay().difference(lastLooked(timer)), now);
  }

  // Every touch of the app's own is told here.
  void _untouched() {
    if (_reach == IdleReach.app) _rule.untouched(_time.now);
  }

  void _told(PersonEvent event) {
    _stood();
    _rule.told(event, _time.now);
    if (event == PersonEvent.woke) return unawaited(_ask());
    _wait();
  }

  void _touched() {
    _said = false;
    _stood();
    _untouched();
    _rule.touched(_time.now);
    // Not at each motion: a timer that ends too early asks and goes on.
    if (_said) _wait();
  }

  Future<void> _ask() async {
    final now = _time.now;
    if (_open case final open? when now - open < patience) return _wait();
    _open = now;
    final question = ++_question;
    _failed++;
    _wait();
    try {
      final reach = (await person.reach()).idle;
      if (question != _question || reach == IdleReach.none) return;
      _reach = reach;
      final asked = _time.now;
      final idle = await person.untouchedFor();
      if (question != _question || idle == null) return;
      _failed = 0;
      // It counted at some time between the question and the answer.
      final now = _time.now;
      final (earliest, _) = _time.touch(asked, idle);
      final (_, latest) = _time.touch(now, idle);
      _rule.answered(now, earliest: earliest, latest: latest);
      _wait();
    } on Object {
      // An app may put a PersonHere of its own in place. It is asked again.
    } finally {
      if (question == _question) _open = null;
    }
  }

  void _wait() {
    _timer?.cancel();
    final time = _ended ? null : _pause();
    _timer = time == null
        ? null
        : ClockTimer(time, () {
            _stood();
            _untouched();
            unawaited(_ask());
          });
  }

  /// How long nothing needs to be asked; null until something else happens.
  Duration? _pause() {
    if (_rule.away) {
      // The unlocking is told, and so are the app's own touches.
      if (_rule.locked || _reach == IdleReach.app) return null;
      return _reach == IdleReach.computer ? look : _again;
    }
    if (_rule.after == null) return null;
    final left = _rule.left(_time.now) ?? Duration.zero;
    // What the system counts in is coarser than a timer.
    final soonest = _failed > 0 && _reach != IdleReach.app
        ? _again
        : const Duration(milliseconds: 50);
    return left > soonest ? left : soonest;
  }

  // Longer each time, for a system that never answers.
  Duration get _again {
    final most = _rule.after ?? const Duration(minutes: 1);
    final time = look * (1 << (_failed - 1).clamp(0, 10));
    return time < most ? time : most;
  }
}
