import 'package:flutter/foundation.dart';

import '../routes/oo_route.dart';
import '../routes/oo_router.dart';

/// Whether a condition holds, as the gateway judged it from the Station's report and the audit
/// log.
enum AttentionCondition {
  /// It holds now, as of the check.
  current,

  /// It happened and has since passed.
  historical,

  /// It was seen, and whether it still holds could not be checked.
  unverified;

  static AttentionCondition named(Object? name) => switch (name) {
    'historical' => historical,
    'unverified' => unverified,
    _ => current,
  };
}

/// What an item or a Run is for the person, as the gateway says it: it waits for them, or it is
/// worth their look. A word the app does not know is read as [worthALook].
enum Attention {
  /// Something only a person can give: a decision, an answer, a secret, a sign-in.
  needsPerson('needs_person'),

  /// A fault or a change, with nothing waiting on the person.
  worthALook('worth_a_look');

  const Attention(this.word);

  /// The gateway's spelling.
  final String word;

  /// The attention a gateway [word] names; `null` (no word, as a Run that needs neither says)
  /// stays `null`, and a word not known is [worthALook].
  static Attention? named(Object? word) => switch (word) {
    null => null,
    'needs_person' => needsPerson,
    _ => worthALook,
  };
}

/// One thing that needs the person, or did, as `GET /v1/user/attention` says it.
@immutable
class AttentionEntry {
  const AttentionEntry({
    required this.id,
    required this.kind,
    required this.condition,
    required this.title,
    required this.scope,
    required this.checkedAt,
    this.attention = Attention.worthALook,
    this.detail,
    this.entityKind,
    this.entityId,
    this.route,
    this.observedAt,
    this.since,
    this.editor,
    this.revision,
  });

  factory AttentionEntry.fromJson(Map<String, dynamic> json) {
    final entity = json['entity'] as Map<String, dynamic>?;
    OoRoute? route;
    OoRoute? editor;
    try {
      if (json['route'] case final Object value) {
        route = OoRoute.fromJson(value);
      }
    } on FormatException {
      route = null;
    }
    try {
      if (json['editor'] case final Object value) {
        editor = redirectRosterRoute(OoRoute.fromJson(value));
      }
    } on FormatException {
      editor = null;
    }
    return AttentionEntry(
      id: json['id'] as String,
      kind: json['kind'] as String,
      condition: AttentionCondition.named(json['condition']),
      attention: Attention.named(json['attention']) ?? Attention.worthALook,
      title: json['title'] as String,
      detail: json['detail'] as String?,
      scope: json['scope'] as String? ?? '',
      checkedAt: (json['checked_at'] as num).toDouble(),
      observedAt: (json['observed_at'] as num?)?.toDouble(),
      since: (json['since'] as num?)?.toDouble(),
      entityKind: entity?['kind'] as String?,
      entityId: entity?['id'] as String?,
      route: route,
      editor: editor,
      revision: json['revision'] as String?,
    );
  }

  final String id;

  /// `blocked_run`, `green_ink`, `held_brief`, `mission_proposal`, `station_dark`,
  /// `config_refused`, `report`, `charge_failed`, `charge_lapsed`, `charge_missing`, `login_needs_person`,
  /// `environment_unreviewed`, `destination_unreviewed`, `source_undescribed` or
  /// `revocation_unread`.
  final String kind;
  final AttentionCondition condition;

  /// Whether it waits for the person or is worth their look: the gateway's rule, never the app's.
  final Attention attention;
  final String title;

  /// Why the condition is what it is, when there is more to say.
  final String? detail;

  /// What was checked: `operation:G` or `station:NAME`.
  final String scope;

  /// When the gateway read its source, as Unix seconds.
  final double checkedAt;

  /// When the Station reported what the item rests on, as Unix seconds.
  final double? observedAt;

  /// When the condition began or happened, as Unix seconds.
  final double? since;
  final String? entityKind;
  final String? entityId;

  /// The page that deals with it.
  final OoRoute? route;

  /// For a refused configuration, the record editor on that Station's own records, where a
  /// change is reviewed and saved.
  final OoRoute? editor;

  /// The configuration revision a refusal names.
  final String? revision;
}

/// How one source of the summary was read.
@immutable
class AttentionCoverage {
  const AttentionCoverage({
    required this.source,
    required this.label,
    required this.status,
    this.unavailable = const [],
    this.notPermitted = const [],
  });

  factory AttentionCoverage.fromJson(Map<String, dynamic> json) =>
      AttentionCoverage(
        source: json['source'] as String,
        label: json['label'] as String,
        status: json['status'] as String,
        unavailable: [
          for (final scope in json['unavailable'] as List<dynamic>? ?? const [])
            scope as String,
        ],
        notPermitted: [
          for (final scope
              in json['not_permitted'] as List<dynamic>? ?? const [])
            scope as String,
        ],
      );

  final String source;
  final String label;

  /// `checked`, `partial`, `not_permitted` or `unavailable`.
  final String status;

  /// Scopes that could not be read now.
  final List<String> unavailable;

  /// Scopes that are not the person's to read.
  final List<String> notPermitted;
}

/// What needs the signed-in person, as the gateway derived it once for the Overview page and
/// for Moneypenny alike.
@immutable
class AttentionSummary {
  const AttentionSummary({
    required this.checkedAt,
    required this.scopeLabel,
    required this.items,
    required this.coverage,
    required this.complete,
    required this.headline,
    this.omitted = 0,
    int? current,
    this.unverified = 0,
    this.historical = 0,
    // ignore: prefer_initializing_formals
  }) : _current = current;

  factory AttentionSummary.fromJson(Map<String, dynamic> json) =>
      AttentionSummary(
        checkedAt: (json['checked_at'] as num).toDouble(),
        scopeLabel:
            (json['scope'] as Map<String, dynamic>)['label'] as String? ?? '',
        items: [
          for (final item in json['items'] as List<dynamic>)
            AttentionEntry.fromJson(item as Map<String, dynamic>),
        ],
        coverage: [
          for (final read in json['coverage'] as List<dynamic>)
            AttentionCoverage.fromJson(read as Map<String, dynamic>),
        ],
        complete: json['complete'] as bool? ?? false,
        headline: json['headline'] as String? ?? '',
        omitted: json['omitted'] as int? ?? 0,
        current: json['current'] as int?,
        unverified: json['unverified'] as int? ?? 0,
        historical: json['historical'] as int? ?? 0,
      );

  /// When the gateway made the checks, as Unix seconds.
  final double checkedAt;

  /// "All accessible Operations" or "Operation G".
  final String scopeLabel;

  /// Current and unverified items first, historical last.
  final List<AttentionEntry> items;
  final List<AttentionCoverage> coverage;

  /// Whether every source was read.
  final bool complete;

  /// The gateway's one-sentence answer, which Moneypenny gets as well.
  final String headline;

  /// Items found past the configured count, left out.
  final int omitted;

  final int? _current;

  /// Items found that are current, counted before the list was cut: the items listed hold fewer
  /// when [omitted] is above zero. A summary that says nothing counts what it lists.
  int get current =>
      _current ??
      items.where((i) => i.condition == AttentionCondition.current).length;

  /// Items found whose present state could not be checked, counted before the list was cut.
  final int unverified;

  /// Conditions found that have passed, counted before the list was cut.
  final int historical;

  /// How many need the person now or may: current and unverified, however many were listed.
  int get openCount => _current == null ? open.length : _current + unverified;

  /// What needs the person now or may: current and unverified items.
  List<AttentionEntry> get open => [
    for (final item in items)
      if (item.condition != AttentionCondition.historical) item,
  ];

  /// Conditions that have passed.
  List<AttentionEntry> get past => [
    for (final item in items)
      if (item.condition == AttentionCondition.historical) item,
  ];

  /// The sources that could not be read, named, or null when all were.
  String? get gaps {
    final missing = [
      for (final read in coverage)
        if (read.unavailable.isNotEmpty) read.label,
    ];
    return missing.isEmpty ? null : 'Could not be read: ${missing.join(', ')}.';
  }

  /// The sources that are not the person's to see, named, or null when there are none.
  String? get hidden {
    final names = [
      for (final read in coverage)
        if (read.notPermitted.isNotEmpty) read.label,
    ];
    return names.isEmpty
        ? null
        : 'Not visible to you, so not included: ${names.join(', ')}.';
  }
}
