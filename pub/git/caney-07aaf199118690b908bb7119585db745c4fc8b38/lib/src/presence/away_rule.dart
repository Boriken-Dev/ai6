import 'person_here.dart';
import 'steady_time.dart';

/// Why the person counts as away.
enum AwayReason {
  /// Nobody touched the computer (or the app, by [PersonHereReach.idle]) for the time asked for.
  untouched,
  locked,
  sleeping,
}

/// Whether the person is away, by what is known and when it was; times are those of one clock that never goes back.
///
/// The person is away from a lock, a sleep, or [after] without a touch on. They are back at the unlocking or, while the screen is not
/// locked, at the first touch after that moment. An unlocking is a touch and ends a sleep, and so does a touch from [grace] after the
/// sleep was told, since a waking may never be told.
final class AwayRule {
  AwayRule({required this.onAway, required this.onBack});

  /// How long after a sleep is announced the computer may still be awake.
  static const grace = Duration(seconds: 5);

  final void Function(AwayReason reason) onAway;
  final void Function() onBack;

  Duration? after;

  bool _away = false, _locked = false;
  // When a sleep was told that has not ended.
  Duration? _asleep;
  // The last touch that is known.
  Duration? _touch;
  // The last thing that sent the person away: a touch before it brings nobody back.
  Duration _left = Duration.zero;

  bool get away => _away;
  bool get locked => _locked;

  /// How long until [after] may have passed; null while no touch is known.
  Duration? left(Duration now) {
    final after = this.after, touch = _touch;
    return after == null || touch == null ? null : after - (now - touch);
  }

  void told(PersonEvent event, Duration now) {
    switch (event) {
      case PersonEvent.locked:
        _locked = true;
        _leave(AwayReason.locked, now);
      case PersonEvent.unlocked:
        _locked = false;
        _asleep = null;
        touched(now);
      case PersonEvent.sleeping:
        _asleep = now;
        _leave(AwayReason.sleeping, now);
      case PersonEvent.woke:
        // A touch while it was going to sleep does not count afterwards either.
        if (_asleep case final asleep?) {
          final awake = asleep + grace;
          _left = _later(_left, now < awake ? now : awake);
        }
        _asleep = null;
    }
  }

  /// A touch, now.
  void touched(Duration now) {
    _touch = _later(_touch, now);
    _return(now);
  }

  /// The system said [now] when the last touch was: not before [earliest], nor after [latest].
  void answered(
    Duration now, {
    required Duration earliest,
    required Duration latest,
  }) {
    _touch = _later(_touch, latest);
    untouched(now);
    // They came and are gone again.
    if (after case final after? when now - earliest >= after) return;
    if (earliest > _left + SteadyTime.slack) _return(earliest);
  }

  /// Every touch until [now] is known.
  void untouched(Duration now) {
    final touch = _touch;
    if (touch != null) _passed(touch, now);
  }

  /// Nothing ran from [ran] until [now], so no touch came.
  void stood(Duration ran, Duration now) => _passed(_later(_touch, ran), now);

  void _passed(Duration from, Duration now) {
    final after = this.after;
    if (_away || after == null || now - from < after) return;
    _leave(AwayReason.untouched, from + after);
  }

  void _leave(AwayReason reason, Duration at) {
    _left = _later(_left, at);
    if (_away) return;
    _away = true;
    onAway(reason);
  }

  void _return(Duration touch) {
    if (!_away || _locked) return;
    final asleep = _asleep;
    if (asleep != null && touch < asleep + grace) return;
    _asleep = null;
    _away = false;
    onBack();
  }

  static Duration _later(Duration? a, Duration b) => a == null || a < b ? b : a;
}
