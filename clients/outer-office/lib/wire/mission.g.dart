// Generated from the shapes in crates/ai6/src/wire.rs, which describe Missions: the brief, each run, usage and where an unstarted Mission stands; a test there
// fails when it differs. To write it: cargo run -p ai6 --features cli --example settings_reference
// dart format off

import 'board.g.dart';

/// The `WireBoardMission` shape.
class WireBoardMission {
  const WireBoardMission({
    required this.operationId,
    required this.missionId,
    this.handle,
    this.runs = const [],
    this.brief,
    this.usage,
    this.history = const [],
    this.conversationTokens,
    this.pending,
    this.revision,
    this.disposition,
    this.nextExposure,
    this.wait,
  });

  /// Project that owns the Mission.
  final String operationId;

  /// AI6 Mission ID: the Mission's UID when it came from the Registry.
  final String missionId;

  /// What the Mission is called now; its ID when the Registry names it no other way.
  final String? handle;

  /// Runs registered for this Mission.
  final List<WireBoardMissionRuns> runs;

  /// Exact Mission brief and sanitized launch manifest published by AI6, when known.
  final WireBoardMissionBrief? brief;

  /// Tokens and cost the Mission's Runs consumed, from the shared Registry ledger; absent until a provider reports usage.
  final WireBoardMissionUsage? usage;

  /// Every run at the Mission, first first, from the shared Run records; empty when no Run was recorded.
  final List<WireBoardMissionHistory> history;

  /// Tokens the Mission's conversation holds, an estimate: what the Runs that resumed one provider session took in (input, output, cache writes). The Station starts a fresh session with a summary once it reaches its compaction setting.
  final int? conversationTokens;

  /// Where a Mission with no Run stands: queued, waiting, retrying a start or failed before one; absent once it has a Run.
  final WireBoardMissionPending? pending;

  /// Where the Mission stands in the Registry, which a delete may name (`if_revision`) to be refused when the Mission has moved on; given by the Mission's own route, not by lists.
  final int? revision;

  /// How the Mission's filed brief stands, apart from the state its Runs last reported: its filed end, a person's verdict on it and the Station that holds or ended it; absent when the Registry names no filed brief for it.
  final WireBoardMissionDisposition? disposition;

  /// The exposure the next Run of a standing Mission will start under, read from its Operation's policy now; absent for a Mission that is not standing. The last Run's own `restrictions` stay what that Run ran under.
  final WireBoardMissionNextExposure? nextExposure;

  /// What its Run waits for once its harness has stopped: a check of its result, by a charge or a person, or the end of a usage limit; absent for one that works or is settled.
  final WireBoardMissionWait? wait;

  factory WireBoardMission.fromJson(Map<String, dynamic> json) => WireBoardMission(
    operationId: json['operation_id'] as String,
    missionId: json['mission_id'] as String,
    handle: json['handle'] == null ? null : json['handle'] as String,
    runs: json['runs'] == null ? const [] : [for (final item0 in json['runs'] as List<dynamic>) WireBoardMissionRuns.fromJson(item0 as Map<String, dynamic>)],
    brief: json['brief'] == null ? null : WireBoardMissionBrief.fromJson(json['brief'] as Map<String, dynamic>),
    usage: json['usage'] == null ? null : WireBoardMissionUsage.fromJson(json['usage'] as Map<String, dynamic>),
    history: json['history'] == null ? const [] : [for (final item0 in json['history'] as List<dynamic>) WireBoardMissionHistory.fromJson(item0 as Map<String, dynamic>)],
    conversationTokens: json['conversation_tokens'] == null ? null : (json['conversation_tokens'] as num).toInt(),
    pending: json['pending'] == null ? null : WireBoardMissionPending.fromJson(json['pending'] as Map<String, dynamic>),
    revision: json['revision'] == null ? null : (json['revision'] as num).toInt(),
    disposition: json['disposition'] == null ? null : WireBoardMissionDisposition.fromJson(json['disposition'] as Map<String, dynamic>),
    nextExposure: json['next_exposure'] == null ? null : WireBoardMissionNextExposure.fromJson(json['next_exposure'] as Map<String, dynamic>),
    wait: json['wait'] == null ? null : WireBoardMissionWait.fromJson(json['wait'] as Map<String, dynamic>),
  );
}

typedef WireBoardMissionRuns = WireBoardRun;

/// Exact Mission brief and sanitized launch manifest published by AI6, when known.
class WireBoardMissionBrief {
  const WireBoardMissionBrief({
    this.name,
    required this.prompt,
    this.agentId,
    this.roleId,
    required this.handlerProvider,
    required this.terminalProvider,
    required this.workingDirectory,
    this.model,
    this.effort,
    this.environmentKeys = const [],
    required this.stationId,
    this.theaterId,
    required this.mode,
    this.provenance,
  });

  /// What to show beside the Mission ID: a person's title, or an issue's title as data.
  final String? name;

  /// Exact task instructions provided to the configured Agent.
  final String prompt;

  /// Configured AI6 Agent identity, if assigned.
  final String? agentId;

  /// Configured Agent role assigned to the Mission, if specified.
  final String? roleId;

  /// Guatiao AgentHandler provider identifier.
  final String handlerProvider;

  /// Guatiao terminal provider identifier.
  final String terminalProvider;

  /// Absolute working directory used for the operation.
  final String workingDirectory;

  /// Model selected by the Agent configuration, if specified.
  final String? model;

  /// Reasoning effort selected by the Agent configuration, if specified.
  final String? effort;

  /// Environment variable names only; values are never published.
  final List<String> environmentKeys;

  /// The Station that supervises the Run.
  final String stationId;

  /// The Theater the harness runs in, when the Station knows it.
  final String? theaterId;

  /// Whether the harness runs on the Theater (`field`) or on the Station, acting on the Theater through its transport (`remote-hands`).
  final String mode;

  /// Where the Mission's brief came from (`origin` `operator`, `source`, `sleeper`, `proposal` or `registry_drop`, with who asked), as the Station recorded it; absent for a Mission started directly on a Station.
  final WireBoardMissionBriefProvenance? provenance;

  factory WireBoardMissionBrief.fromJson(Map<String, dynamic> json) => WireBoardMissionBrief(
    name: json['name'] == null ? null : json['name'] as String,
    prompt: json['prompt'] as String,
    agentId: json['agent_id'] == null ? null : json['agent_id'] as String,
    roleId: json['role_id'] == null ? null : json['role_id'] as String,
    handlerProvider: json['handler_provider'] as String,
    terminalProvider: json['terminal_provider'] as String,
    workingDirectory: json['working_directory'] as String,
    model: json['model'] == null ? null : json['model'] as String,
    effort: json['effort'] == null ? null : json['effort'] as String,
    environmentKeys: json['environment_keys'] == null ? const [] : [for (final item0 in json['environment_keys'] as List<dynamic>) item0 as String],
    stationId: json['station_id'] as String,
    theaterId: json['theater_id'] == null ? null : json['theater_id'] as String,
    mode: json['mode'] as String,
    provenance: json['provenance'] == null ? null : WireBoardMissionBriefProvenance.fromJson(json['provenance'] as Map<String, dynamic>),
  );
}

/// Where the Mission's brief came from (`origin` `operator`, `source`, `sleeper`, `proposal` or `registry_drop`, with who asked), as the Station recorded it; absent for a Mission started directly on a Station.
class WireBoardMissionBriefProvenance {
  const WireBoardMissionBriefProvenance({
    required this.origin,
    this.principal,
    this.reference,
    this.itemUrl,
    required this.receivedAt,
    required this.receivedBy,
    required this.digest,
  });

  /// What kind of entry point accepted the brief.
  final String origin;

  /// Who asked, as AI6 authenticated it: the person's ID, the Source provider, the Sleeper's name, the proposing Agent. `None` for a registry drop.
  final String? principal;

  /// What identifies the request at its principal: the Source item, the Sleeper definition's fingerprint, the proposing Run.
  final String? reference;

  /// The Source item's link, when it has one.
  final String? itemUrl;

  /// When the brief was accepted, as Unix seconds.
  final int receivedAt;

  /// The Station, or `universal-exports` for the gateway, that accepted it.
  final String receivedBy;

  /// `sha256:HEX` of the whole brief record as stored ([`record_digest`]): any change to it after it was accepted, its Operation, assignment, data or text, drops the provenance.
  final String digest;

  factory WireBoardMissionBriefProvenance.fromJson(Map<String, dynamic> json) => WireBoardMissionBriefProvenance(
    origin: json['origin'] as String,
    principal: json['principal'] == null ? null : json['principal'] as String,
    reference: json['reference'] == null ? null : json['reference'] as String,
    itemUrl: json['item_url'] == null ? null : json['item_url'] as String,
    receivedAt: (json['received_at'] as num).toInt(),
    receivedBy: json['received_by'] as String,
    digest: json['digest'] as String,
  );
}

/// Tokens and cost the Mission's Runs consumed, from the shared Registry ledger; absent until a provider reports usage.
class WireBoardMissionUsage {
  const WireBoardMissionUsage({
    required this.total,
    this.runs = const {},
    this.caches = const {},
    this.kinds = const {},
    this.dailyCostMicroUsd = const {},
  });

  /// Everything the Mission's Runs consumed.
  final WireBoardMissionUsageTotal total;

  /// Each Run's share, keyed by AI6 Run ID.
  final Map<String, WireBoardMissionUsageRuns> runs;

  /// Each Run's prompt cache, by AI6 Run ID: the lifetime asked for and the hit rate. A Run recorded before this was kept has none.
  final Map<String, WireBoardMissionUsageCaches> caches;

  /// The same by kind of Run (`mission`, `sleeper`, `review`).
  final Map<String, WireBoardMissionUsageKinds> kinds;

  /// Cost per UTC day (`YYYY-MM-DD`) in micro-dollars, for the last few days.
  final Map<String, int> dailyCostMicroUsd;

  factory WireBoardMissionUsage.fromJson(Map<String, dynamic> json) => WireBoardMissionUsage(
    total: WireBoardMissionUsageTotal.fromJson(json['total'] as Map<String, dynamic>),
    runs: json['runs'] == null ? const {} : {for (final entry in (json['runs'] as Map<String, dynamic>).entries) entry.key: WireBoardMissionUsageRuns.fromJson(entry.value as Map<String, dynamic>)},
    caches: json['caches'] == null ? const {} : {for (final entry in (json['caches'] as Map<String, dynamic>).entries) entry.key: WireBoardMissionUsageCaches.fromJson(entry.value as Map<String, dynamic>)},
    kinds: json['kinds'] == null ? const {} : {for (final entry in (json['kinds'] as Map<String, dynamic>).entries) entry.key: WireBoardMissionUsageKinds.fromJson(entry.value as Map<String, dynamic>)},
    dailyCostMicroUsd: json['daily_cost_micro_usd'] == null ? const {} : {for (final entry in (json['daily_cost_micro_usd'] as Map<String, dynamic>).entries) entry.key: (entry.value as num).toInt()},
  );
}

/// Everything the Mission's Runs consumed.
class WireBoardMissionUsageTotal {
  const WireBoardMissionUsageTotal({
    this.input,
    this.output,
    this.cacheRead,
    this.cacheWrite,
    this.costMicroUsd,
  });

  /// Prompt tokens that were not served from the cache.
  final int? input;

  /// Tokens the model generated.
  final int? output;

  /// Prompt tokens read from the provider's cache.
  final int? cacheRead;

  /// Prompt tokens written to the provider's cache.
  final int? cacheWrite;

  /// Cost in millionths of a dollar.
  final int? costMicroUsd;

  factory WireBoardMissionUsageTotal.fromJson(Map<String, dynamic> json) => WireBoardMissionUsageTotal(
    input: json['input'] == null ? null : (json['input'] as num).toInt(),
    output: json['output'] == null ? null : (json['output'] as num).toInt(),
    cacheRead: json['cache_read'] == null ? null : (json['cache_read'] as num).toInt(),
    cacheWrite: json['cache_write'] == null ? null : (json['cache_write'] as num).toInt(),
    costMicroUsd: json['cost_micro_usd'] == null ? null : (json['cost_micro_usd'] as num).toInt(),
  );
}

typedef WireBoardMissionUsageRuns = WireBoardMissionUsageTotal;

/// The `WireBoardMissionUsageCaches` shape.
class WireBoardMissionUsageCaches {
  const WireBoardMissionUsageCaches({
    required this.kind,
    required this.lifetime,
    this.hitPermille,
  });

  /// The kind of Run.
  final String kind;

  /// The lifetime AI6 asked for.
  final String lifetime;

  /// Thousandths of the Run's prompt tokens the cache served; absent while none were counted.
  final int? hitPermille;

  factory WireBoardMissionUsageCaches.fromJson(Map<String, dynamic> json) => WireBoardMissionUsageCaches(
    kind: json['kind'] as String,
    lifetime: json['lifetime'] as String,
    hitPermille: json['hit_permille'] == null ? null : (json['hit_permille'] as num).toInt(),
  );
}

/// The `WireBoardMissionUsageKinds` shape.
class WireBoardMissionUsageKinds {
  const WireBoardMissionUsageKinds({
    required this.runs,
    this.hitPermille,
  });

  /// Runs of this kind.
  final int runs;

  /// Thousandths of their prompt tokens the cache served; absent while none were counted.
  final int? hitPermille;

  factory WireBoardMissionUsageKinds.fromJson(Map<String, dynamic> json) => WireBoardMissionUsageKinds(
    runs: (json['runs'] as num).toInt(),
    hitPermille: json['hit_permille'] == null ? null : (json['hit_permille'] as num).toInt(),
  );
}

/// The `WireBoardMissionHistory` shape.
class WireBoardMissionHistory {
  const WireBoardMissionHistory({
    required this.number,
    required this.runId,
    this.handle,
    this.providerId,
    this.predecessor,
    required this.station,
    this.theater,
    required this.status,
    this.lost,
    this.endedBy,
    this.lastActivityAt,
    this.checkpointBranch,
    this.route,
    this.rosterRevision,
    this.restrictions = const [],
    this.loadouts = const [],
    this.input,
    this.account,
    this.state,
    this.changes,
    this.verdict,
    this.deliverables = const [],
    this.evidence = const [],
    this.openDeliverables = const [],
    this.evidenceFlags = const [],
    this.probeRequested,
    this.recommendation,
    this.starts = const [],
    this.finalReport,
  });

  /// Which try at the Mission this is, starting at 1.
  final int number;

  /// AI6's Run ID: the run's UID.
  final String runId;

  /// The run's handle, `<mission handle>.<run>`, as the Mission was called when it opened.
  final String? handle;

  /// The provider's Run ID, once issued.
  final String? providerId;

  /// The AI6 Run ID of the run this one replaced.
  final String? predecessor;

  /// The Station that holds, or last held, the Run.
  final String station;

  /// The Theater the harness ran in.
  final String? theater;

  /// `active`, `parked`, `ended` or `lost`.
  final String status;

  /// Why the run was lost; set only when `status` is `lost`.
  final String? lost;

  /// How its harness was seen to end, when the run was lost.
  final WireBoardMissionHistoryEndedBy? endedBy;

  /// When its harness was last seen active, as Unix seconds, when the run was lost.
  final double? lastActivityAt;

  /// The branch its work was last checkpointed to, when it was.
  final String? checkpointBranch;

  /// The handler, model and pool it ran on: as it was started, else as it was launched.
  final WireBoardMissionHistoryRoute? route;

  /// The roster revision it was started on, when recorded.
  final String? rosterRevision;

  /// The restrictions its Operation's exposure policy held an exposed Run to when it started; absent for a Run recorded before this was kept.
  final List<String> restrictions;

  /// The catalog loadouts it was handed at launch, in the order they combined, each with the revision of it then; empty for a Run recorded before this was kept, and for one handed none.
  final List<WireBoardMissionHistoryLoadouts> loadouts;

  /// What a standing order's definition gave it; absent for a Run of any other brief. A finding in `evidence` carries `older_than_input` when what it found predates the Run.
  final WireBoardMissionHistoryInput? input;

  /// The account it drew from, when it drew from a pool.
  final WireBoardMissionHistoryAccount? account;

  /// How its Mission stood at the Run's last write (`done`, `failed`, ...), when recorded.
  final String? state;

  /// How many changes its safe house reported at the end: `0` for a Run that made none, absent when none was reported.
  final int? changes;

  /// What a person found when they checked how it ended.
  final WireBoardMissionHistoryVerdict? verdict;

  /// What the Mission was to deliver, as `kind` or `kind:target`, once the run ended done and went to be verified.
  final List<String> deliverables;

  /// What the Station's probes found of those, oldest first.
  final List<WireBoardMissionHistoryEvidence> evidence;

  /// The deliverables of a verifying run that the findings do not bear out, each with why: what a `done` is refused over, for a person as for a charge, unless they pass over it explicitly.
  final List<WireBoardMissionHistoryOpenDeliverables> openDeliverables;

  /// The findings among `evidence` that are not fresh coverage of this run: another Run's, read before its window, carried over from earlier work, or tied to no Run.
  final List<WireBoardMissionHistoryEvidenceFlags> evidenceFlags;

  /// When a probe was asked for, as Unix seconds, until the Station has run it.
  final double? probeRequested;

  /// What an Operation's charge at `desk` clearance advises for the verifying run, which a person confirms by deciding it the same way.
  final WireBoardMissionHistoryRecommendation? recommendation;

  /// Every start of the run, oldest first: the handler, Station, history and prompt each was given. The prompt's excerpt is data.
  final List<WireBoardMissionHistoryStarts> starts;

  /// The last message its Agent ended a turn with, as data. Only one Mission's detail has it: each can be as long as `[registry.limits.runs] final_report_bytes`.
  final String? finalReport;

  factory WireBoardMissionHistory.fromJson(Map<String, dynamic> json) => WireBoardMissionHistory(
    number: (json['number'] as num).toInt(),
    runId: json['run_id'] as String,
    handle: json['handle'] == null ? null : json['handle'] as String,
    providerId: json['provider_id'] == null ? null : json['provider_id'] as String,
    predecessor: json['predecessor'] == null ? null : json['predecessor'] as String,
    station: json['station'] as String,
    theater: json['theater'] == null ? null : json['theater'] as String,
    status: json['status'] as String,
    lost: json['lost'] == null ? null : json['lost'] as String,
    endedBy: json['ended_by'] == null ? null : WireBoardMissionHistoryEndedBy.fromJson(json['ended_by'] as Map<String, dynamic>),
    lastActivityAt: json['last_activity_at'] == null ? null : (json['last_activity_at'] as num).toDouble(),
    checkpointBranch: json['checkpoint_branch'] == null ? null : json['checkpoint_branch'] as String,
    route: json['route'] == null ? null : WireBoardMissionHistoryRoute.fromJson(json['route'] as Map<String, dynamic>),
    rosterRevision: json['roster_revision'] == null ? null : json['roster_revision'] as String,
    restrictions: json['restrictions'] == null ? const [] : [for (final item0 in json['restrictions'] as List<dynamic>) item0 as String],
    loadouts: json['loadouts'] == null ? const [] : [for (final item0 in json['loadouts'] as List<dynamic>) WireBoardMissionHistoryLoadouts.fromJson(item0 as Map<String, dynamic>)],
    input: json['input'] == null ? null : WireBoardMissionHistoryInput.fromJson(json['input'] as Map<String, dynamic>),
    account: json['account'] == null ? null : WireBoardMissionHistoryAccount.fromJson(json['account'] as Map<String, dynamic>),
    state: json['state'] == null ? null : json['state'] as String,
    changes: json['changes'] == null ? null : (json['changes'] as num).toInt(),
    verdict: json['verdict'] == null ? null : WireBoardMissionHistoryVerdict.fromJson(json['verdict'] as Map<String, dynamic>),
    deliverables: json['deliverables'] == null ? const [] : [for (final item0 in json['deliverables'] as List<dynamic>) item0 as String],
    evidence: json['evidence'] == null ? const [] : [for (final item0 in json['evidence'] as List<dynamic>) WireBoardMissionHistoryEvidence.fromJson(item0 as Map<String, dynamic>)],
    openDeliverables: json['open_deliverables'] == null ? const [] : [for (final item0 in json['open_deliverables'] as List<dynamic>) WireBoardMissionHistoryOpenDeliverables.fromJson(item0 as Map<String, dynamic>)],
    evidenceFlags: json['evidence_flags'] == null ? const [] : [for (final item0 in json['evidence_flags'] as List<dynamic>) WireBoardMissionHistoryEvidenceFlags.fromJson(item0 as Map<String, dynamic>)],
    probeRequested: json['probe_requested'] == null ? null : (json['probe_requested'] as num).toDouble(),
    recommendation: json['recommendation'] == null ? null : WireBoardMissionHistoryRecommendation.fromJson(json['recommendation'] as Map<String, dynamic>),
    starts: json['starts'] == null ? const [] : [for (final item0 in json['starts'] as List<dynamic>) WireBoardMissionHistoryStarts.fromJson(item0 as Map<String, dynamic>)],
    finalReport: json['final_report'] == null ? null : json['final_report'] as String,
  );
}

/// How its harness was seen to end, when the run was lost.
class WireBoardMissionHistoryEndedBy {
  const WireBoardMissionHistoryEndedBy({
    required this.by,
    this.code,
    this.signal,
  });

  /// The kind of end.
  final String by;

  /// The exit code, for [`RunEndKind::ExitCode`].
  final int? code;

  /// The signal, for [`RunEndKind::Signal`].
  final int? signal;

  factory WireBoardMissionHistoryEndedBy.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryEndedBy(
    by: json['by'] as String,
    code: json['code'] == null ? null : (json['code'] as num).toInt(),
    signal: json['signal'] == null ? null : (json['signal'] as num).toInt(),
  );
}

/// The handler, model and pool it ran on: as it was started, else as it was launched.
class WireBoardMissionHistoryRoute {
  const WireBoardMissionHistoryRoute({
    required this.handler,
    this.model,
    this.pool,
  });

  /// The AgentHandler provider.
  final String handler;

  /// The model, when the route or its Agent names one.
  final String? model;

  /// The pool the route names, when it names one.
  final String? pool;

  factory WireBoardMissionHistoryRoute.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryRoute(
    handler: json['handler'] as String,
    model: json['model'] == null ? null : json['model'] as String,
    pool: json['pool'] == null ? null : json['pool'] as String,
  );
}

/// The `WireBoardMissionHistoryLoadouts` shape.
class WireBoardMissionHistoryLoadouts {
  const WireBoardMissionHistoryLoadouts({
    required this.id,
    required this.revision,
  });

  /// The entry's ID (`[loadout.<id>]`).
  final String id;

  /// A digest of everything the Run was handed from it: its servers, sandbox profile, overlays, secret names (never values) and environment.
  final String revision;

  factory WireBoardMissionHistoryLoadouts.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryLoadouts(
    id: json['id'] as String,
    revision: json['revision'] as String,
  );
}

/// What a standing order's definition gave it; absent for a Run of any other brief. A finding in `evidence` carries `older_than_input` when what it found predates the Run.
class WireBoardMissionHistoryInput {
  const WireBoardMissionHistoryInput({
    required this.definition,
    this.sweep,
  });

  /// The revision of the Sleeper's definition the brief was made from: its fingerprint.
  final String definition;

  /// The Source items the brief lists, for a Sleeper that sweeps a Source.
  final WireBoardMissionHistoryInputSweep? sweep;

  factory WireBoardMissionHistoryInput.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryInput(
    definition: json['definition'] as String,
    sweep: json['sweep'] == null ? null : WireBoardMissionHistoryInputSweep.fromJson(json['sweep'] as Map<String, dynamic>),
  );
}

/// The Source items the brief lists, for a Sleeper that sweeps a Source.
class WireBoardMissionHistoryInputSweep {
  const WireBoardMissionHistoryInputSweep({
    required this.source,
    required this.listed,
    required this.leftOut,
    this.through,
  });

  /// The Source instance whose items it lists.
  final String source;

  /// How many items it lists.
  final int listed;

  /// How many items after the settled cursor it left out, for the sweep bound.
  final int leftOut;

  /// The last item listed, which the settled cursor becomes; none when it lists nothing.
  final WireBoardMissionHistoryInputSweepThrough? through;

  factory WireBoardMissionHistoryInputSweep.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryInputSweep(
    source: json['source'] as String,
    listed: (json['listed'] as num).toInt(),
    leftOut: (json['left_out'] as num).toInt(),
    through: json['through'] == null ? null : WireBoardMissionHistoryInputSweepThrough.fromJson(json['through'] as Map<String, dynamic>),
  );
}

/// The last item listed, which the settled cursor becomes; none when it lists nothing.
class WireBoardMissionHistoryInputSweepThrough {
  const WireBoardMissionHistoryInputSweepThrough({
    required this.updated,
    required this.item,
  });

  /// When the Source last changed the item, as the provider spelled it.
  final String updated;

  /// The item's ID at its Source.
  final String item;

  factory WireBoardMissionHistoryInputSweepThrough.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryInputSweepThrough(
    updated: json['updated'] as String,
    item: json['item'] as String,
  );
}

/// The account it drew from, when it drew from a pool.
class WireBoardMissionHistoryAccount {
  const WireBoardMissionHistoryAccount({
    required this.pool,
    required this.account,
  });

  /// The pool ID.
  final String pool;

  /// The account's name in the pool.
  final String account;

  factory WireBoardMissionHistoryAccount.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryAccount(
    pool: json['pool'] as String,
    account: json['account'] as String,
  );
}

/// What a person found when they checked how it ended.
class WireBoardMissionHistoryVerdict {
  const WireBoardMissionHistoryVerdict({
    required this.verdict,
    this.note,
    this.amendment,
    required this.by,
    required this.at,
  });

  /// What they found.
  final String verdict;

  /// Why, in their words.
  final String? note;

  /// For a redispatch, what the next run is told beyond its brief and the reason.
  final String? amendment;

  /// The authenticated person.
  final String by;

  /// When, as Unix seconds.
  final double at;

  factory WireBoardMissionHistoryVerdict.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryVerdict(
    verdict: json['verdict'] as String,
    note: json['note'] == null ? null : json['note'] as String,
    amendment: json['amendment'] == null ? null : json['amendment'] as String,
    by: json['by'] as String,
    at: (json['at'] as num).toDouble(),
  );
}

/// The `WireBoardMissionHistoryEvidence` shape.
class WireBoardMissionHistoryEvidence {
  const WireBoardMissionHistoryEvidence({
    required this.deliverable,
    required this.result,
    required this.detail,
    required this.at,
    this.run,
    this.collected,
    this.prior,
    this.olderThanInput,
  });

  /// What was probed.
  final String deliverable;

  /// What was found.
  final String result;

  /// What was read, in a line: the name that is missing, the address that answered. It may quote what a tracker or a server said, so it is data.
  final String detail;

  /// When the probe ran, as Unix seconds.
  final double at;

  /// The Run (its UID) whose look produced it. Evidence no Run is named for is [`Freshness::Unattributed`].
  final String? run;

  /// The interval it was collected over.
  final WireBoardMissionHistoryEvidenceCollected? collected;

  /// Whether it is context carried over from earlier work and not read for this Run: it counts as coverage only for a deliverable that `accepts_prior`.
  final bool? prior;

  /// When what was found is dated before the Run was given its input, that date, as Unix seconds. A mark for whoever decides: it changes nothing a finding counts for.
  final double? olderThanInput;

  factory WireBoardMissionHistoryEvidence.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryEvidence(
    deliverable: json['deliverable'] as String,
    result: json['result'] as String,
    detail: json['detail'] as String,
    at: (json['at'] as num).toDouble(),
    run: json['run'] == null ? null : json['run'] as String,
    collected: json['collected'] == null ? null : WireBoardMissionHistoryEvidenceCollected.fromJson(json['collected'] as Map<String, dynamic>),
    prior: json['prior'] == null ? null : json['prior'] as bool,
    olderThanInput: json['older_than_input'] == null ? null : (json['older_than_input'] as num).toDouble(),
  );
}

/// The interval it was collected over.
class WireBoardMissionHistoryEvidenceCollected {
  const WireBoardMissionHistoryEvidenceCollected({
    required this.from,
    required this.to,
  });

  /// When the collection began.
  final double from;

  /// When it ended.
  final double to;

  factory WireBoardMissionHistoryEvidenceCollected.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryEvidenceCollected(
    from: (json['from'] as num).toDouble(),
    to: (json['to'] as num).toDouble(),
  );
}

/// The `WireBoardMissionHistoryOpenDeliverables` shape.
class WireBoardMissionHistoryOpenDeliverables {
  const WireBoardMissionHistoryOpenDeliverables({
    required this.deliverable,
    required this.why,
    required this.detail,
    required this.claimed,
  });

  /// The deliverable as declared (`branch:fix-1`).
  final String deliverable;

  /// `not-read`, `not-fresh`, `missing`, `approved-not-used` or `unknown` (nothing could read it).
  final String why;

  /// What was read, when a look says anything.
  final String detail;

  /// Whether the Run's report claimed it and no role or brief declared it.
  final bool claimed;

  factory WireBoardMissionHistoryOpenDeliverables.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryOpenDeliverables(
    deliverable: json['deliverable'] as String,
    why: json['why'] as String,
    detail: json['detail'] as String,
    claimed: json['claimed'] as bool,
  );
}

/// The `WireBoardMissionHistoryEvidenceFlags` shape.
class WireBoardMissionHistoryEvidenceFlags {
  const WireBoardMissionHistoryEvidenceFlags({
    required this.deliverable,
    required this.freshness,
    this.run,
    required this.at,
  });

  /// What was probed.
  final String deliverable;

  /// Where the finding comes from.
  final String freshness;

  /// The Run it was read for, when it names one.
  final String? run;

  /// When it was read, as Unix seconds.
  final double at;

  factory WireBoardMissionHistoryEvidenceFlags.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryEvidenceFlags(
    deliverable: json['deliverable'] as String,
    freshness: json['freshness'] as String,
    run: json['run'] == null ? null : json['run'] as String,
    at: (json['at'] as num).toDouble(),
  );
}

typedef WireBoardMissionHistoryRecommendation = WireBoardMissionHistoryVerdict;

/// The `WireBoardMissionHistoryStarts` shape.
class WireBoardMissionHistoryStarts {
  const WireBoardMissionHistoryStarts({
    required this.at,
    required this.handler,
    required this.station,
    required this.history,
    required this.prompt,
    this.workspace,
  });

  /// When the harness was started, as Unix seconds.
  final double at;

  /// The AgentHandler provider that was started.
  final String handler;

  /// The Station that started it.
  final String station;

  /// Where its conversation came from.
  final WireBoardMissionHistoryStartsHistory history;

  /// What it was told.
  final WireBoardMissionHistoryStartsPrompt prompt;

  /// What was unusual about its working area, when anything was.
  final WireBoardMissionHistoryStartsWorkspace? workspace;

  factory WireBoardMissionHistoryStarts.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryStarts(
    at: (json['at'] as num).toDouble(),
    handler: json['handler'] as String,
    station: json['station'] as String,
    history: WireBoardMissionHistoryStartsHistory.fromJson(switch (json['history']) { final Map<String, dynamic> object => object, _ => const {} }),
    prompt: WireBoardMissionHistoryStartsPrompt.fromJson(json['prompt'] as Map<String, dynamic>),
    workspace: json['workspace'] == null ? null : WireBoardMissionHistoryStartsWorkspace.fromJson(json['workspace'] as Map<String, dynamic>),
  );
}

/// The `WireBoardMissionHistoryStartsHistory` shape.
class WireBoardMissionHistoryStartsHistory {
  const WireBoardMissionHistoryStartsHistory({
    this.resumed,
    this.handOff,
  });

  final WireBoardMissionHistoryStartsHistoryResumed? resumed;

  final WireBoardMissionHistoryStartsHistoryHandOff? handOff;

  factory WireBoardMissionHistoryStartsHistory.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryStartsHistory(
    resumed: json['resumed'] == null ? null : WireBoardMissionHistoryStartsHistoryResumed.fromJson(json['resumed'] as Map<String, dynamic>),
    handOff: json['hand_off'] == null ? null : WireBoardMissionHistoryStartsHistoryHandOff.fromJson(json['hand_off'] as Map<String, dynamic>),
  );
}

/// The `WireBoardMissionHistoryStartsHistoryResumed` shape.
class WireBoardMissionHistoryStartsHistoryResumed {
  const WireBoardMissionHistoryStartsHistoryResumed({
    required this.providerId,
  });

  final String providerId;

  factory WireBoardMissionHistoryStartsHistoryResumed.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryStartsHistoryResumed(
    providerId: json['provider_id'] as String,
  );
}

/// The `WireBoardMissionHistoryStartsHistoryHandOff` shape.
class WireBoardMissionHistoryStartsHistoryHandOff {
  const WireBoardMissionHistoryStartsHistoryHandOff({
    required this.run,
  });

  final String run;

  factory WireBoardMissionHistoryStartsHistoryHandOff.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryStartsHistoryHandOff(
    run: json['run'] as String,
  );
}

/// What it was told.
class WireBoardMissionHistoryStartsPrompt {
  const WireBoardMissionHistoryStartsPrompt({
    required this.excerpt,
    required this.chars,
    required this.sha256,
  });

  /// The first characters of the prompt, as many as `[registry.limits.runs] prompt_excerpt_chars` allows.
  final String excerpt;

  /// Characters in the whole prompt.
  final int chars;

  /// Lowercase hex SHA-256 of the whole prompt's UTF-8 bytes.
  final String sha256;

  factory WireBoardMissionHistoryStartsPrompt.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryStartsPrompt(
    excerpt: json['excerpt'] as String,
    chars: (json['chars'] as num).toInt(),
    sha256: json['sha256'] as String,
  );
}

/// What was unusual about its working area, when anything was.
class WireBoardMissionHistoryStartsWorkspace {
  const WireBoardMissionHistoryStartsWorkspace({
    this.detached,
    this.rolledOver,
    this.staleBase,
  });

  /// The source checkout was on a detached `HEAD`: the work has no branch to be compared with or published to.
  final bool? detached;

  /// The Mission's kept safe house could not be re-attached, so the Run started in a fresh one.
  final WireBoardMissionHistoryStartsWorkspaceRolledOver? rolledOver;

  /// The base names a remote's branch and the remote could not be asked for it, so the work started from what was fetched earlier.
  final WireBoardMissionHistoryStartsWorkspaceStaleBase? staleBase;

  factory WireBoardMissionHistoryStartsWorkspace.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryStartsWorkspace(
    detached: json['detached'] == null ? null : json['detached'] as bool,
    rolledOver: json['rolled_over'] == null ? null : WireBoardMissionHistoryStartsWorkspaceRolledOver.fromJson(json['rolled_over'] as Map<String, dynamic>),
    staleBase: json['stale_base'] == null ? null : WireBoardMissionHistoryStartsWorkspaceStaleBase.fromJson(json['stale_base'] as Map<String, dynamic>),
  );
}

/// The Mission's kept safe house could not be re-attached, so the Run started in a fresh one.
class WireBoardMissionHistoryStartsWorkspaceRolledOver {
  const WireBoardMissionHistoryStartsWorkspaceRolledOver({
    required this.cause,
    required this.reason,
    required this.abandoned,
    required this.changes,
    required this.kept,
    required this.now,
    required this.truncated,
  });

  /// Why the kept safe house could not be re-attached.
  final String cause;

  /// The provider's own words for it.
  final String reason;

  /// Where the safe house it left was.
  final String abandoned;

  /// How many changes the abandoned safe house reported when it was last kept.
  final int changes;

  /// Whether the abandoned directory is still on disk: a rollover deletes nothing.
  final bool kept;

  /// Where the Run works now.
  final String now;

  /// How many characters of the refusal were left out to keep the record within `[safehouses] rollover_reason_chars`; 0 when `reason` is whole.
  final int truncated;

  factory WireBoardMissionHistoryStartsWorkspaceRolledOver.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryStartsWorkspaceRolledOver(
    cause: json['cause'] as String,
    reason: json['reason'] as String,
    abandoned: json['abandoned'] as String,
    changes: (json['changes'] as num).toInt(),
    kept: json['kept'] as bool,
    now: json['now'] as String,
    truncated: (json['truncated'] as num).toInt(),
  );
}

/// The base names a remote's branch and the remote could not be asked for it, so the work started from what was fetched earlier.
class WireBoardMissionHistoryStartsWorkspaceStaleBase {
  const WireBoardMissionHistoryStartsWorkspaceStaleBase({
    required this.base,
    required this.committedAt,
    required this.reason,
  });

  /// The base, as the Operation names it (`origin/main`).
  final String base;

  /// When the newest commit of it that is here was made, as Unix seconds.
  final int committedAt;

  /// Why the remote's own state is not known.
  final String reason;

  factory WireBoardMissionHistoryStartsWorkspaceStaleBase.fromJson(Map<String, dynamic> json) => WireBoardMissionHistoryStartsWorkspaceStaleBase(
    base: json['base'] as String,
    committedAt: (json['committed_at'] as num).toInt(),
    reason: json['reason'] as String,
  );
}

/// Where a Mission with no Run stands: queued, waiting, retrying a start or failed before one; absent once it has a Run.
class WireBoardMissionPending {
  const WireBoardMissionPending({
    required this.state,
    required this.kind,
    this.reason,
    required this.failures,
    this.retryAt,
    this.agent,
    this.station,
    this.name,
    this.at,
    this.placement,
  });

  /// `queued` (waiting for a Station to start it) or `failed` (it failed before a harness started).
  final String state;

  /// `unplaced` (no Station has taken its brief), `waiting` (held back, with the reason), `retrying` (a start failed and will be tried again), `needs_person` (a start failed for a reason only a person's act ends, as `reason` says), `recovering` (waiting to be resumed after a restart), `queued`, `failed`, `filed` (a finished brief that ran no Run) or `already_implemented` (settled because its change was already on its branch).
  final String kind;

  /// Why it waits, why its last start failed, or why it failed.
  final String? reason;

  /// Start tries that failed in a row.
  final int failures;

  /// When the next try is due, as Unix seconds, while it waits out a backoff.
  final double? retryAt;

  /// The Agent assigned, when there is one.
  final String? agent;

  /// The Station that holds it; absent for a brief no Station has taken.
  final String? station;

  /// What to show beside its handle: the brief's name.
  final String? name;

  /// When the Registry last said so, as Unix seconds.
  final double? at;

  /// Whether it failed placement: no Agent could take its brief, so it never became a Mission.
  final bool? placement;

  factory WireBoardMissionPending.fromJson(Map<String, dynamic> json) => WireBoardMissionPending(
    state: json['state'] as String,
    kind: json['kind'] as String,
    reason: json['reason'] == null ? null : json['reason'] as String,
    failures: (json['failures'] as num).toInt(),
    retryAt: json['retry_at'] == null ? null : (json['retry_at'] as num).toDouble(),
    agent: json['agent'] == null ? null : json['agent'] as String,
    station: json['station'] == null ? null : json['station'] as String,
    name: json['name'] == null ? null : json['name'] as String,
    at: json['at'] == null ? null : (json['at'] as num).toDouble(),
    placement: json['placement'] == null ? null : json['placement'] as bool,
  );
}

/// How the Mission's filed brief stands, apart from the state its Runs last reported: its filed end, a person's verdict on it and the Station that holds or ended it; absent when the Registry names no filed brief for it.
class WireBoardMissionDisposition {
  const WireBoardMissionDisposition({
    required this.state,
    this.outcome,
    this.verdict,
    this.owner,
  });

  /// The filed brief's state: `new`, `held`, `claimed`, `done` or `failed`.
  final String state;

  /// How it ended once an end is filed: `done`, `failed`, `blown`, `abandoned`, `lost`, `refused`, `withdrawn` or `already_implemented`; absent while it has none.
  final String? outcome;

  /// What a person found when they checked how it ended.
  final String? verdict;

  /// The Station that holds its claim, else the one that filed its end; absent when neither is recorded.
  final String? owner;

  factory WireBoardMissionDisposition.fromJson(Map<String, dynamic> json) => WireBoardMissionDisposition(
    state: json['state'] as String,
    outcome: json['outcome'] == null ? null : json['outcome'] as String,
    verdict: json['verdict'] == null ? null : json['verdict'] as String,
    owner: json['owner'] == null ? null : json['owner'] as String,
  );
}

/// The exposure the next Run of a standing Mission will start under, read from its Operation's policy now; absent for a Mission that is not standing. The last Run's own `restrictions` stay what that Run ran under.
class WireBoardMissionNextExposure {
  const WireBoardMissionNextExposure({
    this.restrictions = const [],
    this.rosterRevision,
  });

  /// The restrictions the Operation's exposure policy holds an exposed Run to; empty for a policy that restricts nothing.
  final List<String> restrictions;

  /// The roster revision the policy was read at, when the roster has one.
  final String? rosterRevision;

  factory WireBoardMissionNextExposure.fromJson(Map<String, dynamic> json) => WireBoardMissionNextExposure(
    restrictions: json['restrictions'] == null ? const [] : [for (final item0 in json['restrictions'] as List<dynamic>) item0 as String],
    rosterRevision: json['roster_revision'] == null ? null : json['roster_revision'] as String,
  );
}

/// What its Run waits for once its harness has stopped: a check of its result, by a charge or a person, or the end of a usage limit; absent for one that works or is settled.
class WireBoardMissionWait {
  const WireBoardMissionWait({
    required this.runId,
    required this.kind,
    this.by,
    this.since,
    this.until,
    required this.words,
  });

  /// The Run's UID.
  final String runId;

  /// What it waits for.
  final String kind;

  /// Who checks it; absent for a parked Run.
  final String? by;

  /// Since when, as Unix seconds, when recorded.
  final int? since;

  /// When a parked Run goes on, as Unix seconds.
  final double? until;

  /// All of it in a sentence, which every view shows; a time in it reads `N (Unix seconds)`.
  final String words;

  factory WireBoardMissionWait.fromJson(Map<String, dynamic> json) => WireBoardMissionWait(
    runId: json['run_id'] as String,
    kind: json['kind'] as String,
    by: json['by'] == null ? null : json['by'] as String,
    since: json['since'] == null ? null : (json['since'] as num).toInt(),
    until: json['until'] == null ? null : (json['until'] as num).toDouble(),
    words: json['words'] as String,
  );
}
