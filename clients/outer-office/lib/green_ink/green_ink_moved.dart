/// What a green ink decision that was not signed says: the revision it names was not the one that
/// waits, or the server never answered.
library;

import '../held/held_briefs_page.dart' show revealInvisible;

/// The gateway's `409` on a decision: nothing was signed because the revision the person read is
/// not the one that waits, or the request was decided already.
class GreenInkMoved implements Exception {
  const GreenInkMoved({
    required this.signed,
    required this.waiting,
    required this.awaiting,
    required this.revisedBy,
    required this.revisedAt,
    this.decidedBy,
    this.decision,
    this.decidedAt,
  });

  /// `null` when the body does not name a revision: an answer of another kind.
  static GreenInkMoved? tryParse(Object? body) {
    if (body is! Map || body['waiting'] is! int || body['signed'] is! int) {
      return null;
    }
    final decided = body['decided'];
    return GreenInkMoved(
      signed: body['signed'] as int,
      waiting: body['waiting'] as int,
      awaiting: body['awaiting'] as String? ?? 'person',
      revisedBy: body['revised_by'] as String? ?? 'The Agent',
      revisedAt: (body['revised_at'] as num?)?.toDouble() ?? 0,
      decidedBy: decided is Map ? decided['by'] as String? : null,
      decision: decided is Map ? decided['decision'] as String? : null,
      decidedAt: decided is Map ? (decided['at'] as num?)?.toDouble() : null,
    );
  }

  /// The revision the person read.
  final int signed;

  /// The revision that waits now, or was decided.
  final int waiting;

  /// `person` or `agent`: who the request waits for.
  final String awaiting;

  /// The Agent that asked [waiting].
  final String revisedBy;
  final double revisedAt;

  /// Who decided it, `approved`, `rejected` or `expired`, and when; null while it is pending.
  final String? decidedBy;
  final String? decision;
  final double? decidedAt;

  bool get decided => decision != null;

  /// Whether it is another revision that waits for the person, who may read it.
  bool get canReadNext => !decided && awaiting == 'person' && waiting != signed;

  /// The words of OO-05; [at] writes a time of day.
  String words(String Function(double seconds) at) {
    if (decision == 'expired') {
      return 'Nothing was signed. The time ran out at ${at(decidedAt ?? 0)}.';
    }
    if (decided) {
      final did = decision == 'rejected' ? 'refused it' : 'signed it';
      return 'Nothing was signed by you. $decidedBy $did at '
          '${at(decidedAt ?? 0)}.';
    }
    if (awaiting == 'agent') {
      return 'Nothing was signed. The request was sent back to ${revealInvisible(revisedBy)}, '
          'who has not asked again yet. You read revision $signed.';
    }
    return 'Nothing was signed. ${revealInvisible(revisedBy)} changed the request while you '
        'were reading. You read revision $signed; revision $waiting is '
        'waiting now.';
  }

  @override
  String toString() => words((seconds) {
    final time = DateTime.fromMillisecondsSinceEpoch((seconds * 1000).round());
    String two(int n) => n.toString().padLeft(2, '0');
    return '${two(time.hour)}:${two(time.minute)}';
  });
}

/// A decision was posted and no answer came: it is not known if it was signed.
class GreenInkUnknown implements Exception {
  const GreenInkUnknown();

  @override
  String toString() => 'It is not known if this was signed.';
}
