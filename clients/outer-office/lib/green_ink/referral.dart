import 'package:material_ui/material_ui.dart';

import '../held/held_briefs_page.dart' show revealInvisible;
import '../widgets/oo_fact.dart';
import '../widgets/oo_principals.dart';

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
    ],
  );
}
