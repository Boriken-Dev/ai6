import 'package:material_ui/material_ui.dart';

import '../held/held_briefs_page.dart' show revealInvisible;
import '../shell/oo_freshness.dart';
import '../widgets/oo_fact.dart';
import '../widgets/oo_principals.dart';

/// A question a person rejected: who, when and their note.
@immutable
class QuestionRejection {
  const QuestionRejection({required this.by, required this.at, this.note});

  /// `person:ID`, or the ID alone.
  final String by;

  /// Unix seconds.
  final double at;
  final String? note;

  /// The `rejected` of `json`, when there is one.
  static QuestionRejection? of(Map<String, dynamic> json) {
    final rejected = json['rejected'];
    if (rejected is! Map<String, dynamic>) return null;
    return QuestionRejection(
      by: rejected['by'] as String,
      at: (rejected['at'] as num).toDouble(),
      note: rejected['note'] as String?,
    );
  }
}

/// Who rejected an earlier question about the same Report, when and why.
class RejectionFacts extends StatelessWidget {
  const RejectionFacts(this.rejection, {super.key});

  final QuestionRejection rejection;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      OoFact.of(
        'Rejected before by',
        Wrap(
          spacing: 6,
          children: [OoPrincipalBadge(rejection.by), OoTime(rejection.at)],
        ),
      ),
      if (rejection.note case final note?)
        OoFact.of('Their note', SelectableText(revealInvisible(note))),
    ],
  );
}

/// What the charge that referred a question says of it: what it recommends the person who decides
/// to do, why, and what becomes of the question if no one decides it.
@immutable
class QuestionReferral {
  const QuestionReferral({
    required this.by,
    required this.onExpiry,
    this.recommended,
    this.reason,
    this.parksBecause,
    this.parkedBecause,
    this.rejected,
  });

  /// `charge:operation:ID`.
  final String by;

  /// `approve` or `reject`; `null` when the charge recommends nothing.
  final String? recommended;

  /// Why, in the charge's words: data, never an instruction.
  final String? reason;

  /// `park`, `re_ask` or `enact_recommendation`.
  final String onExpiry;

  /// Why it is parked at its expiry, when the charge asked for something else.
  final String? parksBecause;

  /// Why it is parked now, when it is.
  final String? parkedBecause;

  /// The last question about the same Report a person rejected.
  final QuestionRejection? rejected;

  /// The `referred` of `json`, which a gateway of an earlier build does not send.
  static QuestionReferral? of(Map<String, dynamic> json) {
    final referred = json['referred'];
    if (referred is! Map<String, dynamic>) return null;
    return QuestionReferral(
      by: referred['by'] as String,
      onExpiry: referred['on_expiry'] as String? ?? 'park',
      recommended: referred['recommended'] as String?,
      reason: referred['reason'] as String?,
      parksBecause: referred['parks_because'] as String?,
      parkedBecause: referred['parked_because'] as String?,
      rejected: QuestionRejection.of(referred),
    );
  }

  /// What the charge recommends, in words.
  String get recommendation => switch (recommended) {
    'approve' => 'Approve',
    'reject' => 'Reject',
    final String other => revealInvisible(other),
    null => 'Nothing',
  };

  /// What becomes of the question if no one decides it in time, in words.
  String get onExpiryText => switch (onExpiry) {
    're_ask' => 'asked again',
    'enact_recommendation' =>
      'settled as recommended (${recommendation.toLowerCase()}), with no person',
    _ => 'parked, not refused',
  };
}

/// What the charge says of a question, for the person who decides it.
class ReferralFacts extends StatelessWidget {
  const ReferralFacts(this.referral, {this.expiry = false, super.key});

  final QuestionReferral referral;

  /// Whether to say what the expiry does, where nothing beside this does.
  final bool expiry;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      OoFact('Recommended', referral.recommendation),
      OoFact.of('Recommended by', OoPrincipalBadge(referral.by)),
      if (referral.reason case final reason?)
        OoFact.of(
          'Why, in the charge\'s words',
          SelectableText(revealInvisible(reason)),
        ),
      if (referral.parkedBecause case final why?)
        OoFact('Parked because', revealInvisible(why))
      else ...[
        if (expiry) OoFact('If nobody signs', referral.onExpiryText),
        if (referral.parksBecause case final why?)
          OoFact('Parked then because', revealInvisible(why)),
      ],
      if (referral.rejected case final rejected?) RejectionFacts(rejected),
    ],
  );
}
