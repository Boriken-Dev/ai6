import 'package:flutter/foundation.dart';

import 'attachment.dart' show AttachFrame;
import 'charges_model.dart' show WakeBlocked;

/// A message the gateway keeps until a turn of the charge takes it.
@immutable
class KeptMessage {
  const KeptMessage({required this.id, required this.at, required this.text});

  factory KeptMessage.fromJson(Map<String, Object?> json) => KeptMessage(
    id: json['id'] as String? ?? '',
    at: (json['at'] as num?)?.toDouble() ?? 0,
    text: json['text'] as String? ?? '',
  );

  /// Empty while it is on its way to the gateway.
  final String id;
  final double at;
  final String text;
}

/// One page of what this person and a charge said to each other, as the gateway keeps it.
@immutable
class TalkPage {
  const TalkPage({
    this.frames = const [],
    this.before,
    this.waiting = const [],
    this.blocked,
  });

  factory TalkPage.fromJson(Map<String, Object?> json) => TalkPage(
    frames: [
      for (final frame in json['frames'] as List<Object?>? ?? const [])
        AttachFrame.fromJson((frame as Map).cast()),
    ],
    before: (json['before'] as num?)?.toInt(),
    waiting: [
      for (final one in json['waiting'] as List<Object?>? ?? const [])
        KeptMessage.fromJson((one as Map).cast()),
    ],
    blocked: switch (json['blocked']) {
      final Map<Object?, Object?> why => WakeBlocked.fromJson(why.cast()),
      _ => null,
    },
  );

  /// The page's turns, oldest first.
  final List<AttachFrame> frames;

  /// What the page before this one is asked with; null when there is none.
  final int? before;

  /// The person's messages no turn has taken, on the newest page.
  final List<KeptMessage> waiting;

  /// Why no Run may start now; null when nothing stops one.
  final WakeBlocked? blocked;
}

/// A Mission the charge started, and how it ended.
@immutable
class MissionEnd {
  const MissionEnd({
    required this.id,
    required this.at,
    required this.text,
    required this.link,
  });

  final String id;

  /// When it ended, as Unix seconds.
  final double at;

  /// The line that says so.
  final String text;

  /// The app link that opens it.
  final String link;
}

/// This person's conversation with one charge, which is there while no Run of it is live.
abstract interface class ChargeTalk {
  /// The newest page, or the one before [before].
  Future<TalkPage> page({int? before});

  /// Keeps [text] for the Station that runs the charge now or next.
  Future<({KeptMessage kept, WakeBlocked? blocked})> say(String text);

  /// How the Missions the charge started ended, oldest first.
  List<MissionEnd> get ends;

  /// Tells when [ends] may have changed.
  Listenable get changes;
}
