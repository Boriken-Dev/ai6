// Missions, their briefs, Runs and what was found of them.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

class MissionProposalSummary {
  const MissionProposalSummary({
    required this.id,
    required this.operationId,
    required this.parentMissionId,
    required this.proposerAgentId,
    required this.proposerRunId,
    required this.title,
    required this.body,
    required this.role,
    required this.tags,
    required this.priority,
    required this.createdAt,
    this.vetting,
  });

  final String id;
  final String operationId;
  final String parentMissionId;
  final String proposerAgentId;
  final String proposerRunId;
  final String title;
  final String body;
  final String? role;
  final List<String> tags;
  final int priority;
  final double createdAt;

  /// What M's vetting found: `null` until it has looked, empty when the proposal is clean.
  final List<VettingFinding>? vetting;

  factory MissionProposalSummary.fromJson(Map<String, dynamic> json) {
    final brief = json['brief'] as Map<String, dynamic>;
    return MissionProposalSummary(
      id: json['id'] as String,
      operationId: json['operation_id'] as String,
      parentMissionId: json['parent_mission_id'] as String,
      proposerAgentId: json['proposer_agent_id'] as String,
      proposerRunId: json['proposer_run_id'] as String,
      title: brief['title'] as String,
      body: brief['body'] as String? ?? '',
      role: brief['role'] as String?,
      tags: (brief['tags'] as List<dynamic>? ?? const []).cast<String>(),
      priority: brief['priority'] as int? ?? 0,
      createdAt: (json['created_at'] as num).toDouble(),
      vetting: json['vetting'] == null
          ? null
          : vettingFindings(json['vetting'] as Map<String, dynamic>),
    );
  }
}

@immutable
class RunSummary {
  const RunSummary({
    required this.operationId,
    required this.missionId,
    required this.runId,
    required this.state,
    required this.sequence,
    this.reason,
    this.updatedAt,
    this.exposure = const [],
    this.stationId,
    this.number,
    this.agent,
    this.attention,
  });

  final String operationId;
  final String missionId;
  final String runId;
  final String? state;

  /// Why AI6 holds the Run in its state: `green-ink` while a step waits for a person's
  /// approval, `budget` after a spending limit.
  final String? reason;
  final int sequence;

  /// When the gateway last received this Run's state, as Unix seconds; the most
  /// recently updated Run of a Mission carries the Mission's current state.
  final double? updatedAt;

  /// The untrusted input the Run has read (`brief:source`, `tool:WebFetch`, ...).
  final List<String> exposure;

  /// The Station that holds, or last held, the Run; `null` when the gateway has no
  /// record of it.
  final String? stationId;

  /// Which of its Mission's Runs it is, from 1; `null` for one the gateway has no record of.
  final int? number;

  /// The Agent its Mission's brief names; `null` before the brief arrives.
  final String? agent;

  /// What the Run is for the person, as the gateway's one rule says: `needs_person`, `worth_a_look`,
  /// or `null` when it needs neither. A word not known is read as worth a look (`attentionOf`).
  final Attention? attention;

  /// A new state replaces the reason with [reason], and with it what the Run is for the person
  /// ([attention], which the gateway words again at its next read); without one the reason stays.
  RunSummary copyWith({
    String? state,
    int? sequence,
    String? reason,
    Attention? attention,
  }) => RunSummary(
    operationId: operationId,
    missionId: missionId,
    runId: runId,
    state: state ?? this.state,
    reason: state == null ? this.reason : reason,
    sequence: sequence ?? this.sequence,
    updatedAt: state == null
        ? updatedAt
        : DateTime.now().millisecondsSinceEpoch / 1000,
    exposure: exposure,
    stationId: stationId,
    number: number,
    agent: agent,
    attention: state == null ? this.attention : attention,
  );

  factory RunSummary.fromJson(Map<String, dynamic> json) =>
      RunSummary.fromWire(WireBoardRun.fromJson(json));

  /// A Run as the gateway's generated model says it.
  factory RunSummary.fromWire(WireBoardRun wire) => RunSummary(
    operationId: wire.operationId,
    missionId: wire.missionId,
    runId: wire.runId,
    state: wire.state,
    reason: wire.reason,
    sequence: wire.sequence,
    updatedAt: wire.updatedAt,
    exposure: wire.exposure,
    stationId: wire.stationId,
    number: wire.number,
    agent: wire.agent,
    attention: Attention.named(wire.attention),
  );
}

class MissionBriefSummary {
  const MissionBriefSummary({
    required this.operationId,
    required this.missionId,
    this.handle,
    required this.prompt,
    this.name,
    required this.agentId,
    required this.roleId,
    required this.handlerProvider,
    required this.terminalProvider,
    required this.workingDirectory,
    required this.model,
    required this.effort,
    required this.environmentKeys,
    this.stationId,
    this.theaterId,
    this.mode,
    this.origin,
  });

  final String operationId;
  final String missionId;

  /// What the Mission was called when the board was read.
  final String? handle;
  final String prompt;

  /// What to show beside the Mission ID: a person's title, or an issue's title. An issue's is
  /// written by whoever can open one, so it is shown as text and nothing acts on it.
  final String? name;

  /// The issue a brief from a Source came from, as `TRACKER:ITEM`.
  String? get sourceIssue =>
      origin?.origin == 'source' && origin?.reference != null
      ? '${origin?.principal ?? 'source'}:${origin!.reference}'
      : null;

  /// Where the brief came from, as the Station recorded it; `null` for a Mission started
  /// directly on a Station.
  final BriefOrigin? origin;
  final String? agentId;
  final String? roleId;
  final String handlerProvider;
  final String terminalProvider;
  final String workingDirectory;
  final String? model;
  final String? effort;
  final List<String> environmentKeys;
  final String? stationId;
  final String? theaterId;

  /// `field` when the harness runs on the Theater, `remote-hands` when it runs on the
  /// Station and acts on the Theater through its transport.
  final String? mode;

  static MissionBriefSummary? fromMissionJson(Map<String, dynamic> json) =>
      fromWire(WireBoardMission.fromJson(json));

  static MissionBriefSummary? fromWire(WireBoardMission mission) {
    final brief = mission.brief;
    if (brief == null) return null;
    return MissionBriefSummary(
      operationId: mission.operationId,
      missionId: mission.missionId,
      handle: mission.handle,
      prompt: brief.prompt,
      name: brief.name,
      agentId: brief.agentId,
      roleId: brief.roleId,
      handlerProvider: brief.handlerProvider,
      terminalProvider: brief.terminalProvider,
      workingDirectory: brief.workingDirectory,
      model: brief.model,
      effort: brief.effort,
      environmentKeys: brief.environmentKeys,
      stationId: brief.stationId,
      theaterId: brief.theaterId,
      mode: brief.mode,
      origin: switch (brief.provenance) {
        final provenance? => BriefOrigin.fromWire(provenance),
        _ => null,
      },
    );
  }
}

/// Who asked for a Mission: the provenance AI6 recorded where its brief entered.
class BriefOrigin {
  const BriefOrigin({
    required this.origin,
    required this.receivedBy,
    this.principal,
    this.reference,
    this.itemUrl,
  });

  /// `operator`, `source`, `sleeper`, `proposal`, `review` or `registry_drop`.
  final String origin;

  /// The Station, or `universal-exports`, that accepted the brief.
  final String receivedBy;

  /// The person, Source provider, Sleeper or proposing Agent; `null` for a registry drop.
  final String? principal;

  /// The Source item, Sleeper fingerprint or proposing Run.
  final String? reference;
  final String? itemUrl;

  /// A brief nobody AI6 authenticated put into the queue.
  bool get isRegistryDrop => origin == 'registry_drop';

  factory BriefOrigin.fromJson(Map<String, dynamic> json) =>
      BriefOrigin.fromWire(WireBoardMissionBriefProvenance.fromJson(json));

  factory BriefOrigin.fromWire(WireBoardMissionBriefProvenance wire) =>
      BriefOrigin(
        origin: wire.origin,
        receivedBy: wire.receivedBy,
        principal: wire.principal,
        reference: wire.reference,
        itemUrl: wire.itemUrl,
      );

  /// One line for the Mission detail.
  String describe() => switch (origin) {
    'operator' => 'Operator ${principal ?? 'unknown'} via $receivedBy',
    'source' =>
      'Source ${principal ?? 'unknown'} item ${reference ?? 'unknown'}',
    'sleeper' => 'Sleeper ${principal ?? 'unknown'}, fired by $receivedBy',
    'proposal' =>
      'Proposal by Agent ${principal ?? 'unknown'}, approved via $receivedBy',
    'review' => 'Chief of Staff review queued by $receivedBy',
    'registry_drop' =>
      'Dropped into the Registry queue (unauthenticated), found by $receivedBy',
    _ => '$origin via $receivedBy',
  };
}

/// The words a person reads for a verdict's wire spelling.
String verdictWords(String verdict) => switch (verdict) {
  'confirmed' => 'Confirmed',
  'disputed' => 'Disputed',
  'failed-verification' => 'Failed verification',
  _ => verdict,
};

/// What a person found when they checked how a run ended.
class RunVerdictSummary {
  const RunVerdictSummary({required this.verdict, required this.by, this.note});

  /// `confirmed`, `disputed` or `failed-verification`.
  final String verdict;
  final String by;
  final String? note;

  factory RunVerdictSummary.fromWire(WireBoardMissionHistoryVerdict wire) =>
      RunVerdictSummary(verdict: wire.verdict, by: wire.by, note: wire.note);

  /// `Disputed, by PERSON: the tag was never pushed`.
  String describe() =>
      '${verdictWords(verdict)}, by $by${note == null ? '' : ': $note'}';
}

/// One start of a Run: what ran, where, from which history and with what prompt.
class RunStartSummary {
  const RunStartSummary({
    required this.handler,
    required this.station,
    required this.history,
    required this.promptChars,
    required this.excerpt,
    this.oldBase,
  });

  /// That the work started from an earlier fetch of its base, how old and why; `null` for a start
  /// on the newest one.
  final String? oldBase;

  final String handler;
  final String station;

  /// `fresh`, `resumed PROVIDER_ID` or `hand-off RUN`.
  final String history;
  final int promptChars;

  /// The first characters of the prompt, as data.
  final String excerpt;

  factory RunStartSummary.fromWire(
    WireBoardMissionHistoryStarts wire,
  ) => RunStartSummary(
    handler: wire.handler,
    station: wire.station,
    history: switch (wire.history) {
      WireBoardMissionHistoryStartsHistory(resumed: final resumed?) =>
        'resumed ${resumed.providerId}',
      WireBoardMissionHistoryStartsHistory(handOff: final handOff?) =>
        'hand-off ${handOff.run}',
      _ => 'fresh',
    },
    promptChars: wire.prompt.chars,
    excerpt: wire.prompt.excerpt,
    oldBase: switch (wire.workspace?.staleBase) {
      final stale? =>
        'The work started from ${stale.base} as it was last fetched, whose newest commit was '
            'made ${ooMoment(stale.committedAt.toDouble())}; its remote could not be asked for '
            'newer ones: ${stale.reason}',
      _ => null,
    },
  );

  /// `claude on station-alpha, resumed provider-id-7: "carry on" (8 characters)`.
  String describe() =>
      '$handler on $station, $history: "$excerpt" ($promptChars characters)';
}

/// What one probe found of one deliverable.
class ProbeEvidenceSummary {
  const ProbeEvidenceSummary({
    required this.deliverable,
    required this.result,
    required this.detail,
    required this.at,
    this.olderThanInput,
  });

  /// `kind` or `kind:target`.
  final String deliverable;

  /// `found`, `missing`, `unprobed` or `failed`.
  final String result;

  /// What was read, in a line; it may quote a tracker or a server, so it is data.
  final String detail;

  /// When the probe ran, as Unix seconds.
  final double at;

  /// The date of the file or comment found, as Unix seconds, when it is before the Run was
  /// given its input.
  final double? olderThanInput;

  factory ProbeEvidenceSummary.fromWire(WireBoardMissionHistoryEvidence wire) =>
      ProbeEvidenceSummary(
        deliverable: wire.deliverable,
        result: wire.result,
        detail: wire.detail,
        at: wire.at,
        olderThanInput: wire.olderThanInput,
      );
}

/// A deliverable a verifying Mission is still owed, and why: what a `done` is refused over unless
/// the person passes over it on purpose.
@immutable
class OpenDeliverableSummary {
  const OpenDeliverableSummary({
    required this.deliverable,
    required this.why,
    this.detail = '',
    this.claimed = false,
  });

  /// `kind` or `kind:target`.
  final String deliverable;

  /// `not-read`, `not-fresh`, `missing`, `approved-not-used` or `unknown`.
  final String why;

  /// What was read, in a line.
  final String detail;

  /// Whether the Run's report claimed it and nothing declared it.
  final bool claimed;

  factory OpenDeliverableSummary.fromWire(
    WireBoardMissionHistoryOpenDeliverables wire,
  ) => OpenDeliverableSummary(
    deliverable: wire.deliverable,
    why: wire.why,
    detail: wire.detail,
    claimed: wire.claimed,
  );

  /// Why it is open, in words.
  String get whyWords => switch (why) {
    'not-read' => 'not read back yet',
    'not-fresh' => 'its last look was not for this Run',
    'missing' => 'missing',
    'approved-not-used' => 'approved, but no step ran under it',
    'unknown' => 'unknown: nothing could read it',
    final other => other,
  };
}

/// How a Mission's filed brief stands in the Registry, apart from the state its latest Run
/// reported: what the Overview's badges read.
@immutable
class MissionDisposition {
  const MissionDisposition({
    required this.state,
    this.outcome,
    this.verdict,
    this.owner,
  });

  /// The filed brief's state: `new`, `held`, `claimed`, `done` or `failed`.
  final String state;

  /// How it ended once an end is filed (`done`, `failed`, `blown`, `abandoned`, `lost`,
  /// `refused`, `withdrawn`, `already_implemented`); `null` while it has none.
  final String? outcome;

  /// What a person found when they checked how it ended: `confirmed`, `disputed`,
  /// `failed-verification` or `redispatch`.
  final String? verdict;

  /// The Station that holds its claim, else the one that filed its end.
  final String? owner;

  factory MissionDisposition.fromWire(WireBoardMissionDisposition wire) =>
      MissionDisposition(
        state: wire.state,
        outcome: wire.outcome,
        verdict: wire.verdict,
        owner: wire.owner,
      );

  /// Whether an end is filed for it, of any kind.
  bool get settled => outcome != null;

  /// Whether it ended done and a person confirmed it.
  bool get succeeded => outcome == 'done' && verdict == 'confirmed';
}

/// What a Mission's Run waits for once its harness has stopped, as the gateway read it.
class MissionWait {
  const MissionWait({
    required this.runId,
    required this.kind,
    required this.words,
    this.by,
  });

  factory MissionWait.fromWire(WireBoardMissionWait wire) => MissionWait(
    runId: wire.runId,
    kind: wire.kind,
    by: wire.by,
    words: wire.words,
  );

  final String runId;

  /// `check` for a Run that ended and waits to be checked, `parked` for one that goes on by itself.
  final String kind;

  /// `charge` or `person`: who checks it.
  final String? by;

  /// All of it in a sentence, its times as numbers ([localTimes]).
  final String words;

  bool get isCheck => kind == 'check';
}

/// Where a Mission with no Run stands, as the gateway read it from the Registry.
class PendingMission {
  const PendingMission({
    required this.state,
    required this.kind,
    this.reason,
    this.failures = 0,
    this.retryAt,
    this.agent,
    this.station,
    this.name,
    this.at,
  });

  /// `queued` or `failed`.
  final String state;

  /// `unplaced`, `waiting`, `retrying`, `needs_person`, `recovering`, `queued`, `failed`, `filed`
  /// or `already_implemented`.
  final String kind;

  /// Why it waits, why its last start failed, or why it failed. Text of a Station or an
  /// Agent's setup, shown as it is.
  final String? reason;

  /// Start tries that failed in a row.
  final int failures;

  /// When the next try is due, as Unix seconds, while it waits out a backoff.
  final double? retryAt;
  final String? agent;

  /// The Station that holds it; `null` for a brief no Station has taken.
  final String? station;

  /// What to show beside its handle.
  final String? name;

  /// When the Registry last said so, as Unix seconds.
  final double? at;

  factory PendingMission.fromJson(Map<String, dynamic> json) =>
      PendingMission.fromWire(WireBoardMissionPending.fromJson(json));

  /// Where a Mission with no Run stands, as the gateway's generated model says it.
  factory PendingMission.fromWire(WireBoardMissionPending wire) =>
      PendingMission(
        state: wire.state,
        kind: wire.kind,
        reason: wire.reason,
        failures: wire.failures,
        retryAt: wire.retryAt,
        agent: wire.agent,
        station: wire.station,
        name: wire.name,
        at: wire.at,
      );

  /// What it is doing, in words, at [now] (Unix seconds): `Retrying: 3 starts failed, next try
  /// today at 12:02, in 2 min`.
  String describe(double now) => switch (kind) {
    'unplaced' => 'Waiting for a Station to take it',
    'waiting' => 'Waiting: it has not started',
    'retrying' =>
      'Retrying: $failures ${failures == 1 ? 'start' : 'starts'} failed'
          '${_next(now)}',
    'recovering' => 'Waiting to be resumed after a restart',
    'needs_person' => 'Needs a person: it cannot start as things are',
    'failed' => 'Failed before it started',
    'filed' => name ?? stateLine(state, reason),
    'already_implemented' =>
      reason == null ? 'Already implemented' : 'Already implemented: $reason',
    _ => 'Queued',
  };

  String _next(double now) {
    final at = retryAt;
    if (at == null) return '';
    return at > now ? ', next try ${ooMoment(at)}' : ', next try due';
  }
}

/// One run at a Mission: where it ran and how it stands.
class MissionRunSummary {
  const MissionRunSummary({
    required this.number,
    required this.station,
    required this.status,
    this.deliverables = const [],
    this.evidence = const [],
    this.openDeliverables = const [],
    this.probeRequested,
    this.runId,
    this.handle,
    this.theater,
    this.lost,
    this.checkpointBranch,
    this.route,
    this.verdict,
    this.finalReport,
    this.starts = const [],
    this.state,
    this.changes,
  });

  final int number;

  /// How its Mission stood at the run's last write, when recorded.
  final String? state;

  /// How many changes its safe house reported: 0 made none, null reported nothing.
  final int? changes;

  /// AI6's ID for this run, its UID, apart from the provider's Run ID.
  final String? runId;

  /// The run's handle, `<mission handle>.<run>`, as the Mission was called when it opened.
  final String? handle;
  final String station;
  final String? theater;

  /// `active`, `parked`, `ended` or `lost`.
  final String status;

  /// Why the run was lost, when it was.
  final String? lost;

  /// The branch its work was last checkpointed to, when it was.
  final String? checkpointBranch;

  /// The handler, model and pool it ran on, once it was launched.
  final String? route;

  /// What a person found when they checked how it ended.
  final RunVerdictSummary? verdict;

  /// The last message its Agent ended a turn with, as data; only one Mission's detail has it.
  final String? finalReport;

  /// What the Mission was to deliver, as `kind` or `kind:target`, once it went verifying.
  final List<String> deliverables;

  /// What the Station's probes found of those, oldest first.
  final List<ProbeEvidenceSummary> evidence;

  /// What a verifying run is still owed, each with why; a `done` is refused over them unless the
  /// person passes over them on purpose.
  final List<OpenDeliverableSummary> openDeliverables;

  /// When a probe was asked for, as Unix seconds, until the Station has run it.
  final double? probeRequested;

  /// Every start of the run, oldest first.
  final List<RunStartSummary> starts;

  /// `handler model (pool name)`, from what a Run record says of its route.
  static String? _routeOf(WireBoardMissionHistoryRoute? route) {
    if (route == null) return null;
    return [
      route.handler,
      if (route.model case final String model) model,
      if (route.pool case final String pool) '(pool $pool)',
    ].join(' ');
  }

  factory MissionRunSummary.fromJson(Map<String, dynamic> json) =>
      MissionRunSummary.fromWire(WireBoardMissionHistory.fromJson(json));

  factory MissionRunSummary.fromWire(WireBoardMissionHistory wire) =>
      MissionRunSummary(
        number: wire.number,
        runId: wire.runId,
        handle: wire.handle,
        station: wire.station,
        status: wire.status,
        theater: wire.theater,
        lost: wire.lost,
        checkpointBranch: wire.checkpointBranch,
        route: _routeOf(wire.route),
        verdict: switch (wire.verdict) {
          final verdict? => RunVerdictSummary.fromWire(verdict),
          _ => null,
        },
        finalReport: wire.finalReport,
        state: wire.state,
        changes: wire.changes,
        deliverables: wire.deliverables,
        evidence: wire.evidence
            .map(ProbeEvidenceSummary.fromWire)
            .toList(growable: false),
        openDeliverables: wire.openDeliverables
            .map(OpenDeliverableSummary.fromWire)
            .toList(growable: false),
        probeRequested: wire.probeRequested,
        starts: wire.starts
            .map(RunStartSummary.fromWire)
            .toList(growable: false),
      );

  /// What the run produced, in words: never "succeeded", and "no result recorded" is not
  /// "no changes made".
  String get changesLabel => switch (changes) {
    null => 'no result recorded',
    0 => 'no changes made',
    1 => '1 file changed',
    final count => '$count files changed',
  };

  /// How the run ended: a `done` says whether a person checked it.
  String? get outcomeLabel => switch (state) {
    null => null,
    'done' =>
      verdict?.verdict == 'confirmed'
          ? 'done (verified)'
          : 'done (not verified)',
    final other => other,
  };

  String describe() => [
    'Run $number',
    status,
    'Station $station',
    if (theater case final theater?) 'Theater $theater',
  ].join(' · ');
}
