import 'package:flutter/foundation.dart' show immutable;

import '../shell/operation_names.dart';

/// One line of a charge's logbook.
@immutable
class ChargeLogLine {
  const ChargeLogLine({
    required this.at,
    required this.kind,
    required this.text,
  });

  factory ChargeLogLine.fromJson(Map<String, dynamic> json) => ChargeLogLine(
    at: (json['at'] as num).toDouble(),
    kind: json['kind'] as String,
    text: json['text'] as String,
  );

  final double at;

  /// `turn`, `started`, `resumed`, `fresh`, `quota`, `station` or `agent`.
  final String kind;
  final String text;
}

/// A charge as Universal Exports lists it: who keeps it, where it runs, when it last woke, and
/// what the person may do with it.
@immutable
class ChargeSummary {
  const ChargeSummary({
    required this.scope,
    required this.held,
    required this.turnsLastHour,
    required this.canConverse,
    required this.canInterrupt,
    this.turnUnderWay = false,
    this.pendingMessages = 0,
    this.pendingMessagesMore = false,
    this.unconsumedApprovals = const [],
    this.wakes = const [],
    this.agent,
    this.handler,
    this.model,
    this.routes = 0,
    this.configured = false,
    this.missing = false,
    this.why,
    this.fromTemplate = false,
    this.keptBy,
    this.station,
    this.lastWake,
    this.contextTokens,
    this.lastSpent,
    this.lastTurn,
    this.lastMessage,
    this.lastMessageAt,
    this.blocked,
    this.leaseExpires,
    this.logbook = const [],
  });

  factory ChargeSummary.fromJson(Map<String, dynamic> json) {
    final route = json['route'] as Map<String, dynamic>?;
    final last = json['last_message'] as Map<String, dynamic>?;
    return ChargeSummary(
      scope: json['scope'] as String,
      agent: json['agent'] as String?,
      handler: route?['handler'] as String?,
      model: route?['model'] as String?,
      routes: (route?['routes'] as num?)?.toInt() ?? 0,
      configured: json['configured'] as bool? ?? false,
      missing: json['missing'] as bool? ?? false,
      why: json['why'] as String?,
      fromTemplate: json['from_template'] as bool? ?? false,
      keptBy: json['kept_by'] as String?,
      station: json['station'] as String?,
      held: json['held'] as bool? ?? false,
      leaseExpires: (json['lease_expires'] as num?)?.toDouble(),
      lastWake: (json['last_wake'] as num?)?.toDouble(),
      contextTokens: (json['context_tokens'] as num?)?.toInt(),
      lastSpent: _lastSpent(json['spent']),
      lastTurn: json['last_turn'] as String?,
      lastMessage: last?['text'] as String?,
      lastMessageAt: (last?['at'] as num?)?.toDouble(),
      blocked: json['blocked'] is Map<String, dynamic>
          ? WakeBlocked.fromJson(json['blocked'] as Map<String, dynamic>)
          : null,
      turnsLastHour: (json['turns_last_hour'] as num?)?.toInt() ?? 0,
      canConverse: json['can_converse'] as bool? ?? false,
      canInterrupt: json['can_interrupt'] as bool? ?? false,
      turnUnderWay: json['running'] as bool? ?? false,
      pendingMessages: (json['pending_messages'] as num?)?.toInt() ?? 0,
      pendingMessagesMore: json['pending_messages_more'] as bool? ?? false,
      unconsumedApprovals: [
        for (final one
            in json['unconsumed_approvals'] as List<dynamic>? ?? const [])
          UnconsumedApproval.fromJson(one as Map<String, dynamic>),
      ],
      wakes: [
        for (final one in json['wakes'] as List<dynamic>? ?? const [])
          ChargeWake.fromJson(one as Map<String, dynamic>),
      ],
      logbook: [
        for (final line in json['logbook'] as List<dynamic>? ?? const [])
          ChargeLogLine.fromJson(line as Map<String, dynamic>),
      ],
    );
  }

  static ({String day, int tokens})? _lastSpent(Object? days) {
    final last = (days as List<dynamic>?)?.lastOrNull as Map<String, dynamic>?;
    if (last == null) return null;
    final spent = last['spent'] as Map<String, dynamic>;
    return (
      day: last['day'] as String,
      tokens: [
        for (final part in const ['input', 'output', 'cache_write'])
          (spent[part] as num?)?.toInt() ?? 0,
      ].fold(0, (sum, part) => sum + part),
    );
  }

  /// `m`, `operation:<codename>` or `station:<id>`.
  final String scope;
  final String? agent;
  final String? handler;
  final String? model;

  /// How many routes the Agent has.
  final int routes;
  final bool configured;

  /// Whether no record keeps it although M and every Station must have a charge: the row
  /// stands for the gap, and [why] says what is lacking.
  final bool missing;

  /// Why it is missing or cannot start, in the words of the Station or the roster.
  final String? why;

  /// Whether a Station has no record of its own and the `station:*` template keeps it.
  final bool fromTemplate;

  /// The scope of the charge above that keeps this Operation, which has none of its own.
  final String? keptBy;

  /// The Station holding its lease; `null` when none does.
  final String? station;

  /// Whether a Station holds the charge's lease: with none, nothing runs it.
  final bool held;
  final double? leaseExpires;
  final double? lastWake;

  /// Tokens its conversation held at its last turn, an upper bound; the Station starts a fresh
  /// Run with the logbook once this reaches its compaction setting.
  final int? contextTokens;

  /// The last day its turns took any tokens, and how many: input, output and cache writes.
  final ({String day, int tokens})? lastSpent;

  /// What its last turn recorded: what woke it, and the start of what it said.
  final String? lastTurn;

  /// The last thing it answered this person, and when, as Unix seconds.
  final String? lastMessage;
  final double? lastMessageAt;

  /// Why a message sent now would wait; null when nothing stops its turn.
  final WakeBlocked? blocked;
  final int turnsLastHour;

  /// Whether the person may attach to it, type to it and answer it.
  final bool canConverse;

  /// Whether a turn is under way now, under a Station's live lease.
  final bool turnUnderWay;

  /// Whether the person may interrupt its turn, and so ask it to run now.
  final bool canInterrupt;

  /// Messages queued for its Agent that no turn has taken yet.
  final int pendingMessages;

  /// Whether more messages wait than [pendingMessages] counts.
  final bool pendingMessagesMore;

  /// Approvals a person signed that no charge has acted on, with the wakes that passed each by.
  final List<UnconsumedApproval> unconsumedApprovals;

  /// The wakes a person asked for that wait, and recent ones a Station took with the turn each
  /// started, oldest first.
  final List<ChargeWake> wakes;

  /// Its logbook, oldest first; only in the detail read.
  final List<ChargeLogLine> logbook;

  /// Whether this is the `station:*` record that keeps every Station with none of its own.
  bool get isTemplate => scope == 'station:*';

  /// Whose charge it is: `M`, `Operation Guatiao` (its name, else its ID), `Station worker`, or
  /// `Every Station without its own` for the template.
  String get title => switch (scope.split(':')) {
    ['m'] => 'M',
    ['station', '*'] => 'Every Station without its own',
    ['operation', ...final rest] =>
      'Operation ${OperationNames.of(rest.join(':'))}',
    ['station', ...final rest] => 'Station ${rest.join(':')}',
    _ => scope,
  };

  /// `m`, `operation` or `station`.
  String get kind => scope.split(':').first;

  /// The Operation the charge keeps; `null` for M's and a Station's.
  String? get operationId =>
      kind == 'operation' ? scope.substring('operation:'.length) : null;

  /// The Station the charge keeps; `null` for M's and an Operation's.
  String? get keptStationId =>
      kind == 'station' ? scope.substring('station:'.length) : null;

  /// The Run's state as the list can know it. Whether a turn is under way shows in the live
  /// view, which hears it from the Run.
  String get state => held ? 'running' : 'stopped';

  /// The Agent and the model it reaches, as one line.
  String get agentLine {
    final who = agent ?? 'No Agent';
    final how = [?handler, ?model].join(' · ');
    final more = routes > 1 ? ' (+${routes - 1} more routes)' : '';
    return how.isEmpty ? who : '$who · $how$more';
  }
}

/// What a missing charge says in one line: the Chief of Station a Station lacks, or M's charge.
String missingChargeTitle(String scope) => switch (scope.split(':')) {
  ['m'] => 'M has no charge',
  ['station', ...final rest] =>
    'No Chief of Station keeps Station ${rest.join(':')}',
  _ => 'No charge keeps $scope',
};

/// The route's fields for the charge [scope], the inverse of [ChargeSummary.scope].
Map<String, String> chargeRouteFields(String scope) =>
    switch (scope.split(':')) {
      ['m'] => const {'charge': 'm'},
      ['operation', ...final rest] => {'operation_id': rest.join(':')},
      ['station', ...final rest] => {'station_id': rest.join(':')},
      _ => const {},
    };

/// An approval a person signed that no step has taken up and the charge has not answered.
@immutable
class UnconsumedApproval {
  const UnconsumedApproval({
    required this.request,
    required this.mission,
    required this.wakes,
  });

  factory UnconsumedApproval.fromJson(Map<String, dynamic> json) =>
      UnconsumedApproval(
        request: json['request'] as String? ?? '',
        mission: json['mission'] as String? ?? '',
        wakes: (json['wakes'] as num?)?.toInt() ?? 0,
      );

  /// The approval request's ID.
  final String request;

  /// The Mission it is for.
  final String mission;

  /// The charge's turns that passed it by.
  final int wakes;
}

/// A wake a person asked for ("Run now"): waiting for a Station, or taken with the turn it started.
@immutable
class ChargeWake {
  const ChargeWake({
    required this.id,
    required this.by,
    required this.started,
    this.turnAt,
    this.takenBy,
    this.run,
    this.blocked,
  });

  factory ChargeWake.fromJson(Map<String, dynamic> json) => ChargeWake(
    id: json['id'] as String? ?? '',
    by: json['by'] as String? ?? '',
    started: json['stage'] == 'started',
    turnAt: (json['turn_at'] as num?)?.toDouble(),
    takenBy: json['taken_by'] as String?,
    run: json['run'] as String?,
    blocked: json['blocked'] is Map<String, dynamic>
        ? WakeBlocked.fromJson(json['blocked'] as Map<String, dynamic>)
        : null,
  );

  final String id;
  final String by;

  /// Whether a Station took it and began the turn it asked for.
  final bool started;

  /// When that turn began, as Unix seconds.
  final double? turnAt;
  final String? takenBy;

  /// The Run the turn took, once it ended.
  final String? run;

  /// Why a waiting wake has not been taken.
  final WakeBlocked? blocked;
}

/// Why a waiting wake has not been taken: the first reason that is true, typed on the wire.
@immutable
class WakeBlocked {
  const WakeBlocked({
    required this.reason,
    this.station,
    this.agent,
    this.why,
    this.used,
    this.limit,
    this.nextAt,
  });

  factory WakeBlocked.fromJson(Map<String, dynamic> json) => WakeBlocked(
    reason: json['reason'] as String? ?? '',
    station: json['station'] as String?,
    agent: json['agent'] as String?,
    why: json['why'] as String?,
    used: (json['used'] as num?)?.toInt(),
    limit: (json['limit'] as num?)?.toInt(),
    nextAt: (json['next_at'] as num?)?.toDouble(),
  );

  /// `no_station`, `lease_lapsed`, `agent_cannot_start` or `turns_used`.
  final String reason;
  final String? station;
  final String? agent;
  final String? why;
  final int? used;
  final int? limit;
  final double? nextAt;

  /// The reason in words; [format] says a Unix time (`nextAt`) as the person reads it.
  String words(String Function(double seconds) format) => switch (reason) {
    'no_station' => 'no Station holds the charge',
    'lease_lapsed' => 'the lease of Station ${station ?? '?'} has lapsed',
    'agent_cannot_start' =>
      'its Agent${agent == null ? '' : ' $agent'} cannot start: ${why ?? ''}',
    'turns_used' =>
      'the hour\'s turns are used ($used of $limit)'
          '${nextAt == null ? '' : '; the next may start at ${format(nextAt!)}'}',
    _ => 'a reason this app does not know: $reason',
  };
}
