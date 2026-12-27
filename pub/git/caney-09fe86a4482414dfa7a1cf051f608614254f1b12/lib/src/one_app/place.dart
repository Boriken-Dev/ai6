import '../link/channel.dart';

/// Where the starts of an app meet: the one that holds it is the first, and hears of the others.
abstract interface class AppPlace {
  /// Takes the place, or reaches the one that has it.
  Future<Attempt> attempt();
}

sealed class Attempt {
  const Attempt();
}

/// It is this start's until [release], or until the process ends in whatever way.
final class PlaceTaken extends Attempt {
  const PlaceTaken(this.seconds, this.release);

  /// A channel from each later start.
  final Stream<LinkChannel> seconds;
  final Future<void> Function() release;
}

/// Another start has it, at the other end of [channel].
final class PlaceHeld extends Attempt {
  const PlaceHeld(this.channel, {this.since});
  final LinkChannel channel;

  /// About when that one began; it may be later, and never much earlier. Null where the system does not say.
  final DateTime? since;
}

/// Another start has it and does not listen yet, or is just going: ask again.
final class PlaceBusy extends Attempt {
  const PlaceBusy();
}

/// The system does not let this start reach the one that has it.
final class PlaceDenied extends Attempt {
  const PlaceDenied();
}

/// Nothing here can say who is first.
final class PlaceMissing extends Attempt {
  const PlaceMissing(this.why);
  final String why;
}
