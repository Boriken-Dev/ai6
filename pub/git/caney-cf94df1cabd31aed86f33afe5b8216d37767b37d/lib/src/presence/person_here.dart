import 'package:flutter/foundation.dart';

import 'platform_io.dart' if (dart.library.js_interop) 'platform_web.dart';

/// What the system told of the person's session, once each.
enum PersonEvent {
  /// The screen is locked, or on Windows the remote session was left.
  locked,
  unlocked,

  /// The computer goes to sleep.
  sleeping,
  woke,
}

/// Whose keys and pointer [PersonHere.untouchedFor] goes by.
enum IdleReach {
  /// The whole computer's, whichever program has them.
  computer,

  /// Those of the app's own windows: a person at work in another program looks away.
  app,

  /// Nobody's: this system does not say.
  none,
}

/// What this system can tell.
@immutable
final class PersonHereReach {
  const PersonHereReach({
    required this.idle,
    required this.lock,
    required this.sleep,
  });

  /// A system that tells nothing.
  static const nothing = PersonHereReach(
    idle: IdleReach.none,
    lock: false,
    sleep: false,
  );

  final IdleReach idle;

  /// Whether [PersonEvent.locked] and [PersonEvent.unlocked] are told.
  final bool lock;

  /// Whether [PersonEvent.sleeping] and [PersonEvent.woke] are told.
  final bool sleep;

  @override
  bool operator ==(Object other) =>
      other is PersonHereReach &&
      other.idle == idle &&
      other.lock == lock &&
      other.sleep == sleep;

  @override
  int get hashCode => Object.hash(idle, lock, sleep);

  @override
  String toString() =>
      'PersonHereReach(idle: ${idle.name}, lock: $lock, sleep: $sleep)';
}

/// Whether the person is at the computer. No call asks for a permission, and none throws.
abstract interface class PersonHere {
  /// How long ago the last key or pointer was, by what [reach] says; null where this system does not say, or did not answer.
  ///
  /// Of the app's own windows it counts from the first question or `WhenAway` on: nothing was heard before.
  Future<Duration?> untouchedFor();

  /// Tells each lock, unlock, sleep and wake once, and a listener that comes while the screen is locked [PersonEvent.locked] first.
  /// The system is listened to while somebody listens here, and cancelling completes once nothing of that is left.
  Stream<PersonEvent> get events;

  /// What this system can tell now. On Linux it changes with the desktop's services.
  Future<PersonHereReach> reach();
}

final PersonHere _ofSystem = createPersonHere();

/// The one put in place by `TestPersonHere`.
PersonHere? personHereForTesting;

/// This computer's.
PersonHere get personHere => personHereForTesting ?? _ofSystem;
