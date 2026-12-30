// Generated from the shapes in crates/ai6/src/wire.rs, which describe Stations: the board of Stations, their Theaters, health and settings reports; a test there
// fails when it differs. To write it: cargo run -p ai6 --features cli --example settings_reference
// dart format off

import 'board.g.dart';

/// The `WireStationBoard` shape.
class WireStationBoard {
  const WireStationBoard({
    this.stations = const [],
    this.headquartersStation,
    this.gatewayDegraded = const [],
    this.gatewaySettings,
    this.operations = const [],
  });

  /// Registered daemon Stations visible through an authorized Operation.
  final List<WireStationBoardStations> stations;

  /// Current elected Headquarters Station, when visible and its lease is live.
  final String? headquartersStation;

  /// What keeps the gateway itself from being whole while it serves: a stored record it left out, a part of its settings file it refused. Empty when it is whole, and for a person who reads no Station.
  final List<WireStationBoardGatewayDegraded> gatewayDegraded;

  /// What the gateway's own settings are against the policy in force, reported to Station readers: the policy, the findings and the notices; absent for a person who reads no Station.
  final WireStationBoardGatewaySettings? gatewaySettings;

  /// The Operations the person may read, from the Stations and the tree of Operations they publish, each with its nearest readable ancestor.
  final List<WireStationBoardOperations> operations;

  factory WireStationBoard.fromJson(Map<String, dynamic> json) => WireStationBoard(
    stations: json['stations'] == null ? const [] : [for (final item0 in json['stations'] as List<dynamic>) WireStationBoardStations.fromJson(item0 as Map<String, dynamic>)],
    headquartersStation: json['headquarters_station'] == null ? null : json['headquarters_station'] as String,
    gatewayDegraded: json['gateway_degraded'] == null ? const [] : [for (final item0 in json['gateway_degraded'] as List<dynamic>) WireStationBoardGatewayDegraded.fromJson(item0 as Map<String, dynamic>)],
    gatewaySettings: json['gateway_settings'] == null ? null : WireStationBoardGatewaySettings.fromJson(json['gateway_settings'] as Map<String, dynamic>),
    operations: json['operations'] == null ? const [] : [for (final item0 in json['operations'] as List<dynamic>) WireStationBoardOperations.fromJson(item0 as Map<String, dynamic>)],
  );
}

/// The `WireStationBoardStations` shape.
class WireStationBoardStations {
  const WireStationBoardStations({
    required this.stationId,
    this.handlers = const [],
    required this.healthy,
    required this.headquarters,
    required this.seen,
    this.roles = const [],
    required this.running,
    required this.capacity,
    this.operations = const [],
    this.theaters = const [],
    this.resources,
    this.config,
    this.headOfStation,
    this.settings,
    this.degraded = const [],
    this.repositoryNotes = const {},
    this.queue = const [],
    this.sourcePolls = const [],
    this.stopped,
  });

  /// Daemon Station identity.
  final String stationId;

  /// The Agent handlers it has loaded, as it reported at check-in.
  final List<String> handlers;

  /// Whether the latest check-in is within the 45-second health window.
  final bool healthy;

  /// Whether this Station currently holds the elected Headquarters lease.
  final bool headquarters;

  /// Unix timestamp of the last Station check-in.
  final double seen;

  /// Station roles reported at check-in.
  final List<String> roles;

  /// Active runs reported at check-in.
  final int running;

  /// Mission execution capacity reported at check-in.
  final int capacity;

  /// Operations visible to this user that the Station can host.
  final List<String> operations;

  /// Theaters the Station reaches; its own host is always the `local` Theater.
  final List<WireStationBoardStationsTheaters> theaters;

  /// The host's CPUs, load and memory as the Station last sampled them, with the sample time; absent from a Station that does not report them.
  final WireStationBoardStationsResources? resources;

  /// The configuration the Station runs: its roster revision, what it refused and which changed files wait for a restart; absent from a Station that does not report it.
  final WireStationBoardStationsConfig? config;

  /// The latest report its Head of Station filed: a summary and typed findings; absent until one is filed.
  final WireStationBoardStationsHeadOfStation? headOfStation;

  /// What the Station's configuration is against the policy in force: the policy's name, the findings (one per setting outside it, with the rule's layer and whether it reports or refuses) and the runtime notices. The findings of an Operation are those of the Operations the person may read; absent when the Station reports none or the caller may not read the Station.
  final WireStationBoardStationsSettings? settings;

  /// What keeps the Station from being whole while it runs: a refused library, a Source it cannot poll or write to, Runs making no progress. Empty when it is whole; only a person who reads the Station sees it.
  final List<WireStationBoardStationsDegraded> degraded;

  /// For each Operation the person may read that has a checkout and no repository address, why its branches cannot be checked and the checkout's `origin` to confirm as the `repository` (redacted; shown, never used). Empty when every one has an address.
  final Map<String, String> repositoryNotes;

  /// The Missions waiting in the Station's own queue, to start or to be resumed, of the Operations this user may read.
  final List<WireStationBoardStationsQueue> queue;

  /// How the polls of each Source go, of the Operations the person may read. Only the Headquarters Station polls, so any other has none.
  final List<WireStationBoardStationsSourcePolls> sourcePolls;

  /// Set while a person or a deploy has said the Station is stopped on purpose: until when, by whom and why. Nobody is woken for its silence until then; the mark is shown wherever the Station is, since it hides a fault if it is forgotten.
  final WireStationBoardStationsStopped? stopped;

  factory WireStationBoardStations.fromJson(Map<String, dynamic> json) => WireStationBoardStations(
    stationId: json['station_id'] as String,
    handlers: json['handlers'] == null ? const [] : [for (final item0 in json['handlers'] as List<dynamic>) item0 as String],
    healthy: json['healthy'] as bool,
    headquarters: json['headquarters'] as bool,
    seen: (json['seen'] as num).toDouble(),
    roles: json['roles'] == null ? const [] : [for (final item0 in json['roles'] as List<dynamic>) item0 as String],
    running: (json['running'] as num).toInt(),
    capacity: (json['capacity'] as num).toInt(),
    operations: json['operations'] == null ? const [] : [for (final item0 in json['operations'] as List<dynamic>) item0 as String],
    theaters: json['theaters'] == null ? const [] : [for (final item0 in json['theaters'] as List<dynamic>) WireStationBoardStationsTheaters.fromJson(item0 as Map<String, dynamic>)],
    resources: json['resources'] == null ? null : WireStationBoardStationsResources.fromJson(json['resources'] as Map<String, dynamic>),
    config: json['config'] == null ? null : WireStationBoardStationsConfig.fromJson(json['config'] as Map<String, dynamic>),
    headOfStation: json['head_of_station'] == null ? null : WireStationBoardStationsHeadOfStation.fromJson(json['head_of_station'] as Map<String, dynamic>),
    settings: json['settings'] == null ? null : WireStationBoardStationsSettings.fromJson(json['settings'] as Map<String, dynamic>),
    degraded: json['degraded'] == null ? const [] : [for (final item0 in json['degraded'] as List<dynamic>) WireStationBoardStationsDegraded.fromJson(item0 as Map<String, dynamic>)],
    repositoryNotes: json['repository_notes'] == null ? const {} : {for (final entry in (json['repository_notes'] as Map<String, dynamic>).entries) entry.key: entry.value as String},
    queue: json['queue'] == null ? const [] : [for (final item0 in json['queue'] as List<dynamic>) WireStationBoardStationsQueue.fromJson(item0 as Map<String, dynamic>)],
    sourcePolls: json['source_polls'] == null ? const [] : [for (final item0 in json['source_polls'] as List<dynamic>) WireStationBoardStationsSourcePolls.fromJson(item0 as Map<String, dynamic>)],
    stopped: json['stopped'] == null ? null : WireStationBoardStationsStopped.fromJson(json['stopped'] as Map<String, dynamic>),
  );
}

/// The `WireStationBoardStationsTheaters` shape.
class WireStationBoardStationsTheaters {
  const WireStationBoardStationsTheaters({
    required this.id,
    required this.access,
    this.host,
    this.provider,
    this.labels = const {},
    this.capabilities,
    this.agents,
    this.egress,
    this.harnesses = const [],
    this.workdir,
    this.unavailable,
    this.findings = const [],
    this.notices = const [],
    this.requires,
    this.report,
    this.madeFor,
    this.resources,
    this.runs,
  });

  /// Theater identifier.
  final String id;

  /// How the Station reaches it: `local`, `ssh` or `transport`.
  final String access;

  /// SSH host, for an `ssh` Theater.
  final String? host;

  /// The transport provider, for a `transport` Theater.
  final String? provider;

  /// Theater labels.
  final Map<String, String> labels;

  /// What the Station's transport can do on the Theater: `terminal`, `run`, `files`, `forward`, and the host's `os` and `arch` when known. Absent from a Station that does not report it.
  final WireStationBoardStationsTheatersCapabilities? capabilities;

  /// Where the harness may run: `auto`, `local` or `remote-hands`.
  final String? agents;

  /// How the Theater reaches the provider's API: `direct`, `proxy`, `station` or `none`.
  final String? egress;

  /// Harnesses installed on the Theater, as declared.
  final List<String> harnesses;

  /// The directory a remote-hands Mission works in when its Operation names no path.
  final String? workdir;

  /// Why the Station cannot reach the Theater now, when it cannot.
  final String? unavailable;

  /// What the Theater's record is outside the policy in force: the Station's findings of section `theater:<id>`.
  final List<WireStationBoardStationsTheatersFindings> findings;

  /// Credentials found on the Theater outside AI6's leases, which no policy rule covers.
  final List<WireStationBoardStationsTheatersNotices> notices;

  /// What the Theater must have before Runs run there.
  final WireStationBoardStationsTheatersRequires? requires;

  /// What the Station's last probe found there: versions, free space, unmet requirements.
  final WireStationBoardStationsTheatersReport? report;

  /// The Mission an ephemeral Theater was made for.
  final String? madeFor;

  /// Its CPUs, load and memory as last sampled, with the sample time; absent until a sample succeeds.
  final WireStationBoardStationsTheatersResources? resources;

  /// Runs the Station is running there; omitted when none.
  final int? runs;

  factory WireStationBoardStationsTheaters.fromJson(Map<String, dynamic> json) => WireStationBoardStationsTheaters(
    id: json['id'] as String,
    access: json['access'] as String,
    host: json['host'] == null ? null : json['host'] as String,
    provider: json['provider'] == null ? null : json['provider'] as String,
    labels: json['labels'] == null ? const {} : {for (final entry in (json['labels'] as Map<String, dynamic>).entries) entry.key: entry.value as String},
    capabilities: json['capabilities'] == null ? null : WireStationBoardStationsTheatersCapabilities.fromJson(json['capabilities'] as Map<String, dynamic>),
    agents: json['agents'] == null ? null : json['agents'] as String,
    egress: json['egress'] == null ? null : json['egress'] as String,
    harnesses: json['harnesses'] == null ? const [] : [for (final item0 in json['harnesses'] as List<dynamic>) item0 as String],
    workdir: json['workdir'] == null ? null : json['workdir'] as String,
    unavailable: json['unavailable'] == null ? null : json['unavailable'] as String,
    findings: json['findings'] == null ? const [] : [for (final item0 in json['findings'] as List<dynamic>) WireStationBoardStationsTheatersFindings.fromJson(item0 as Map<String, dynamic>)],
    notices: json['notices'] == null ? const [] : [for (final item0 in json['notices'] as List<dynamic>) WireStationBoardStationsTheatersNotices.fromJson(item0 as Map<String, dynamic>)],
    requires: json['requires'] == null ? null : WireStationBoardStationsTheatersRequires.fromJson(json['requires'] as Map<String, dynamic>),
    report: json['report'] == null ? null : WireStationBoardStationsTheatersReport.fromJson(json['report'] as Map<String, dynamic>),
    madeFor: json['made_for'] == null ? null : json['made_for'] as String,
    resources: json['resources'] == null ? null : WireStationBoardStationsTheatersResources.fromJson(json['resources'] as Map<String, dynamic>),
    runs: json['runs'] == null ? null : (json['runs'] as num).toInt(),
  );
}

/// What the Station's transport can do on the Theater: `terminal`, `run`, `files`, `forward`, and the host's `os` and `arch` when known. Absent from a Station that does not report it.
class WireStationBoardStationsTheatersCapabilities {
  const WireStationBoardStationsTheatersCapabilities({
    this.terminal,
    this.run,
    this.files,
    this.forward,
    this.os,
    this.arch,
    this.notes = const [],
  });

  /// [`Transport::open_terminal`] works.
  final bool? terminal;

  /// [`Transport::run`] works.
  final bool? run;

  /// [`Transport::read_file`], [`Transport::write_file`] and [`Transport::list_dir`] work.
  final bool? files;

  /// [`Transport::forward`] works.
  final bool? forward;

  /// The host's operating system, when known.
  final String? os;

  /// The host's CPU architecture, when known.
  final String? arch;

  /// Facts an operator should see, such as the host key trusted on first use.
  final List<String> notes;

  factory WireStationBoardStationsTheatersCapabilities.fromJson(Map<String, dynamic> json) => WireStationBoardStationsTheatersCapabilities(
    terminal: json['terminal'] == null ? null : json['terminal'] as bool,
    run: json['run'] == null ? null : json['run'] as bool,
    files: json['files'] == null ? null : json['files'] as bool,
    forward: json['forward'] == null ? null : json['forward'] as bool,
    os: json['os'] == null ? null : json['os'] as String,
    arch: json['arch'] == null ? null : json['arch'] as String,
    notes: json['notes'] == null ? const [] : [for (final item0 in json['notes'] as List<dynamic>) item0 as String],
  );
}

/// The `WireStationBoardStationsTheatersFindings` shape.
class WireStationBoardStationsTheatersFindings {
  const WireStationBoardStationsTheatersFindings({
    required this.policy,
    required this.layer,
    required this.section,
    required this.key,
    required this.value,
    this.written,
    required this.rule,
    this.note,
    required this.reason,
    required this.response,
  });

  /// Effective policy name (`default`, `open`, or a named policy).
  final String policy;

  /// Policy layer that supplied the rule (`install`, `system`, or `record`).
  final String layer;

  /// Section name (`station`, `operation:G`, `facts`, `provider:agent/claude`, ...).
  final String section;

  /// Key path inside the section.
  final String key;

  /// Display string of the judged value, masking secrets as `Type(***)`.
  final String value;

  /// The value as a person writes it (`true`, `[a, b]`, `1024 bytes`, `***`), which the sentences show. Empty from a Station that does not send it.
  final String? written;

  /// Rule that was unmet.
  final WireStationBoardStationsTheatersFindingsRule rule;

  /// Optional rule note.
  final String? note;

  /// Machine reason in snake_case (`differs`, `below_rank`, ...).
  final String reason;

  /// Configured action (`report` or `refuse`).
  final String response;

  factory WireStationBoardStationsTheatersFindings.fromJson(Map<String, dynamic> json) => WireStationBoardStationsTheatersFindings(
    policy: json['policy'] as String,
    layer: json['layer'] as String,
    section: json['section'] as String,
    key: json['key'] as String,
    value: json['value'] as String,
    written: json['written'] == null ? null : json['written'] as String,
    rule: WireStationBoardStationsTheatersFindingsRule.fromJson(json['rule'] as Map<String, dynamic>),
    note: json['note'] == null ? null : json['note'] as String,
    reason: json['reason'] as String,
    response: json['response'] as String,
  );
}

/// Rule that was unmet.
class WireStationBoardStationsTheatersFindingsRule {
  const WireStationBoardStationsTheatersFindingsRule({
    required this.expect,
    this.value,
    this.values = const [],
    this.rank,
  });

  /// Expectation kind (`equal`, `at_least`, `at_most`, `within`, `one_of`, `subset_of`, `items_equal`, `required`, `absent`, `arms`, `any`).
  final String expect;

  /// Comparison value text for scalar or range rules.
  final String? value;

  /// Allowed or expected items for list rules.
  final List<String> values;

  /// Which way the setting's values rank, for `at_least` and `at_most`: `ascending` when a larger value ranks higher, `descending` when a smaller one does. Absent for every other rule.
  final String? rank;

  factory WireStationBoardStationsTheatersFindingsRule.fromJson(Map<String, dynamic> json) => WireStationBoardStationsTheatersFindingsRule(
    expect: json['expect'] as String,
    value: json['value'] == null ? null : json['value'] as String,
    values: json['values'] == null ? const [] : [for (final item0 in json['values'] as List<dynamic>) item0 as String],
    rank: json['rank'] == null ? null : json['rank'] as String,
  );
}

/// The `WireStationBoardStationsTheatersNotices` shape.
class WireStationBoardStationsTheatersNotices {
  const WireStationBoardStationsTheatersNotices({
    required this.classValue,
    required this.kind,
    required this.path,
    this.value,
    this.defaultValue,
    this.detail,
    this.scope,
  });

  /// The reason this notice is shown.
  final String classValue;

  /// What the notice states.
  final String kind;

  /// The setting the notice is about, or the thing it names when it is not one setting.
  final String path;

  /// The effective value, as it is shown.
  final String? value;

  /// The default the value is compared with, as it is shown.
  final String? defaultValue;

  /// Why it matters, or what went wrong.
  final String? detail;

  /// The Run, Theater or file the notice is scoped to, when it is one.
  final String? scope;

  factory WireStationBoardStationsTheatersNotices.fromJson(Map<String, dynamic> json) => WireStationBoardStationsTheatersNotices(
    classValue: json['class'] as String,
    kind: json['kind'] as String,
    path: json['path'] as String,
    value: json['value'] == null ? null : json['value'] as String,
    defaultValue: json['default'] == null ? null : json['default'] as String,
    detail: json['detail'] == null ? null : json['detail'] as String,
    scope: json['scope'] == null ? null : json['scope'] as String,
  );
}

/// What the Theater must have before Runs run there.
class WireStationBoardStationsTheatersRequires {
  const WireStationBoardStationsTheatersRequires({
    this.os,
    this.harnesses = const [],
    this.tools = const [],
    this.diskMb,
  });

  /// The operating system, as transports report it: `linux`, `macos`, `freebsd`, `windows`.
  final String? os;

  /// Agent harness CLIs, named after their AgentHandler provider (`claude`, `codex`). A Theater that lists harnesses runs only those in field mode.
  final List<String> harnesses;

  /// Other programs Runs use there (`git`, `cargo`).
  final List<String> tools;

  /// Free space, in MiB, in the Theater's `workdir` (the transport's default directory when it has none).
  final int? diskMb;

  factory WireStationBoardStationsTheatersRequires.fromJson(Map<String, dynamic> json) => WireStationBoardStationsTheatersRequires(
    os: json['os'] == null ? null : json['os'] as String,
    harnesses: json['harnesses'] == null ? const [] : [for (final item0 in json['harnesses'] as List<dynamic>) item0 as String],
    tools: json['tools'] == null ? const [] : [for (final item0 in json['tools'] as List<dynamic>) item0 as String],
    diskMb: json['disk_mb'] == null ? null : (json['disk_mb'] as num).toInt(),
  );
}

/// What the Station's last probe found there: versions, free space, unmet requirements.
class WireStationBoardStationsTheatersReport {
  const WireStationBoardStationsTheatersReport({
    required this.checkedAt,
    this.os,
    this.found = const {},
    this.freeMb,
    this.resources,
    this.unmet = const [],
    this.ambient = const [],
    this.error,
  });

  /// When it was taken, as Unix seconds.
  final int checkedAt;

  /// The operating system: what the transport reported, else what `uname` said.
  final String? os;

  /// Programs found, by name, with the first line each printed for `--version`.
  final Map<String, String> found;

  /// Free MiB in the working directory, when the Theater reported it.
  final int? freeMb;

  /// The Theater's CPUs, load and memory, within its container's limits when it is one.
  final WireStationBoardStationsTheatersReportResources? resources;

  /// Requirements the Theater does not meet.
  final List<WireStationBoardStationsTheatersReportUnmet> unmet;

  /// Credentials already on the Theater outside AI6's leases (a credential helper, a login, an agent socket): a notice, not an error.
  final List<String> ambient;

  /// Why the probe could not finish; the other fields are then empty.
  final String? error;

  factory WireStationBoardStationsTheatersReport.fromJson(Map<String, dynamic> json) => WireStationBoardStationsTheatersReport(
    checkedAt: (json['checked_at'] as num).toInt(),
    os: json['os'] == null ? null : json['os'] as String,
    found: json['found'] == null ? const {} : {for (final entry in (json['found'] as Map<String, dynamic>).entries) entry.key: entry.value as String},
    freeMb: json['free_mb'] == null ? null : (json['free_mb'] as num).toInt(),
    resources: json['resources'] == null ? null : WireStationBoardStationsTheatersReportResources.fromJson(json['resources'] as Map<String, dynamic>),
    unmet: json['unmet'] == null ? const [] : [for (final item0 in json['unmet'] as List<dynamic>) WireStationBoardStationsTheatersReportUnmet.fromJson(item0 as Map<String, dynamic>)],
    ambient: json['ambient'] == null ? const [] : [for (final item0 in json['ambient'] as List<dynamic>) item0 as String],
    error: json['error'] == null ? null : json['error'] as String,
  );
}

/// The Theater's CPUs, load and memory, within its container's limits when it is one.
class WireStationBoardStationsTheatersReportResources {
  const WireStationBoardStationsTheatersReportResources({
    this.cpus,
    this.cpuPercent,
    this.load1m,
    this.memoryTotalMb,
    this.memoryAvailableMb,
    this.sampledAt,
  });

  /// CPUs available: the host's count, or a fraction under a container's CPU quota.
  final double? cpus;

  /// How busy the CPUs were since the previous sample, 0 to 100.
  final double? cpuPercent;

  /// The one-minute load average; Windows has none.
  final double? load1m;

  /// Memory in MiB: the host's, or a container's memory limit when lower.
  final int? memoryTotalMb;

  /// Memory in MiB that new work can still use.
  final int? memoryAvailableMb;

  /// When it was sampled, as Unix seconds.
  final int? sampledAt;

  factory WireStationBoardStationsTheatersReportResources.fromJson(Map<String, dynamic> json) => WireStationBoardStationsTheatersReportResources(
    cpus: json['cpus'] == null ? null : (json['cpus'] as num).toDouble(),
    cpuPercent: json['cpu_percent'] == null ? null : (json['cpu_percent'] as num).toDouble(),
    load1m: json['load_1m'] == null ? null : (json['load_1m'] as num).toDouble(),
    memoryTotalMb: json['memory_total_mb'] == null ? null : (json['memory_total_mb'] as num).toInt(),
    memoryAvailableMb: json['memory_available_mb'] == null ? null : (json['memory_available_mb'] as num).toInt(),
    sampledAt: json['sampled_at'] == null ? null : (json['sampled_at'] as num).toInt(),
  );
}

/// The `WireStationBoardStationsTheatersReportUnmet` shape.
class WireStationBoardStationsTheatersReportUnmet {
  const WireStationBoardStationsTheatersReportUnmet({
    required this.name,
    required this.requirement,
    required this.reason,
  });

  /// The program's name, or `os` or `disk`.
  final String name;

  /// The requirement as written: `claude>=2.1`, `os linux`, `2048 MiB free`.
  final String requirement;

  /// Why it is not met, in words an operator can act on.
  final String reason;

  factory WireStationBoardStationsTheatersReportUnmet.fromJson(Map<String, dynamic> json) => WireStationBoardStationsTheatersReportUnmet(
    name: json['name'] as String,
    requirement: json['requirement'] as String,
    reason: json['reason'] as String,
  );
}

typedef WireStationBoardStationsTheatersResources = WireStationBoardStationsTheatersReportResources;

typedef WireStationBoardStationsResources = WireStationBoardStationsTheatersReportResources;

/// The configuration the Station runs: its roster revision, what it refused and which changed files wait for a restart; absent from a Station that does not report it.
class WireStationBoardStationsConfig {
  const WireStationBoardStationsConfig({
    this.revision,
    this.refused = const [],
    this.needsRestart = const [],
  });

  /// The [`ConfigRevision`] it runs, in decimal: a digest can pass the 2^53 a JSON number holds exactly.
  final String? revision;

  /// Why it refused the newest configuration, while it keeps running the last good one.
  final List<String> refused;

  /// Families changed since it started that only a restart applies, such as `theater`, or files a Station still reads beside its provider, such as the `cables` file.
  final List<String> needsRestart;

  factory WireStationBoardStationsConfig.fromJson(Map<String, dynamic> json) => WireStationBoardStationsConfig(
    revision: json['revision'] == null ? null : json['revision'] as String,
    refused: json['refused'] == null ? const [] : [for (final item0 in json['refused'] as List<dynamic>) item0 as String],
    needsRestart: json['needs_restart'] == null ? const [] : [for (final item0 in json['needs_restart'] as List<dynamic>) item0 as String],
  );
}

/// The latest report its Head of Station filed: a summary and typed findings; absent until one is filed.
class WireStationBoardStationsHeadOfStation {
  const WireStationBoardStationsHeadOfStation({
    required this.station,
    required this.at,
    required this.summary,
    this.findings = const [],
    this.mission,
    this.agent,
  });

  /// The Station it reports on.
  final String station;

  /// When it was filed, as Unix seconds.
  final int at;

  /// What the charge saw and did, in a few lines.
  final String summary;

  /// What needs the operator's eye.
  final List<WireStationBoardStationsHeadOfStationFindings> findings;

  /// The Mission that filed it, when one did; the Station's charge is no Mission.
  final String? mission;

  /// The Agent that filed it.
  final String? agent;

  factory WireStationBoardStationsHeadOfStation.fromJson(Map<String, dynamic> json) => WireStationBoardStationsHeadOfStation(
    station: json['station'] as String,
    at: (json['at'] as num).toInt(),
    summary: json['summary'] as String,
    findings: json['findings'] == null ? const [] : [for (final item0 in json['findings'] as List<dynamic>) WireStationBoardStationsHeadOfStationFindings.fromJson(item0 as Map<String, dynamic>)],
    mission: json['mission'] == null ? null : json['mission'] as String,
    agent: json['agent'] == null ? null : json['agent'] as String,
  );
}

/// The `WireStationBoardStationsHeadOfStationFindings` shape.
class WireStationBoardStationsHeadOfStationFindings {
  const WireStationBoardStationsHeadOfStationFindings({
    required this.kind,
    required this.severity,
    required this.text,
  });

  /// What it is about.
  final String kind;

  /// How much it matters.
  final String severity;

  /// What was found, in a sentence an operator can act on.
  final String text;

  factory WireStationBoardStationsHeadOfStationFindings.fromJson(Map<String, dynamic> json) => WireStationBoardStationsHeadOfStationFindings(
    kind: json['kind'] as String,
    severity: json['severity'] as String,
    text: json['text'] as String,
  );
}

/// What the Station's configuration is against the policy in force: the policy's name, the findings (one per setting outside it, with the rule's layer and whether it reports or refuses) and the runtime notices. The findings of an Operation are those of the Operations the person may read; absent when the Station reports none or the caller may not read the Station.
class WireStationBoardStationsSettings {
  const WireStationBoardStationsSettings({
    required this.policy,
    this.findings = const [],
    this.notices = const [],
  });

  /// Effective policy name (`default`, `open`, or a named policy).
  final String policy;

  /// Every finding outside the effective policy.
  final List<WireStationBoardStationsSettingsFindings> findings;

  /// Runtime notices (unreadable files, non-default runtime states, permission warnings).
  final List<WireStationBoardStationsSettingsNotices> notices;

  factory WireStationBoardStationsSettings.fromJson(Map<String, dynamic> json) => WireStationBoardStationsSettings(
    policy: json['policy'] as String,
    findings: json['findings'] == null ? const [] : [for (final item0 in json['findings'] as List<dynamic>) WireStationBoardStationsSettingsFindings.fromJson(item0 as Map<String, dynamic>)],
    notices: json['notices'] == null ? const [] : [for (final item0 in json['notices'] as List<dynamic>) WireStationBoardStationsSettingsNotices.fromJson(item0 as Map<String, dynamic>)],
  );
}

typedef WireStationBoardStationsSettingsFindings = WireStationBoardStationsTheatersFindings;

typedef WireStationBoardStationsSettingsNotices = WireStationBoardStationsTheatersNotices;

/// The `WireStationBoardStationsDegraded` shape.
class WireStationBoardStationsDegraded {
  const WireStationBoardStationsDegraded({
    required this.kind,
    required this.subject,
    required this.reason,
    this.depends = const [],
  });

  /// What kind of thing it is: `library`, `source-poll`, `source-write`, `charge`, `charge-missing`, `charge-unstartable`, `charge-limit`, `report-notice`, `revocation`, `prompt-key` or `sessions`.
  final String kind;

  /// What it names: a library's file, a Source's tracker, a charge's scope or the Station's Runs.
  final String subject;

  /// Why, in a sentence.
  final String reason;

  /// What cannot work while it lasts, one line each.
  final List<String> depends;

  factory WireStationBoardStationsDegraded.fromJson(Map<String, dynamic> json) => WireStationBoardStationsDegraded(
    kind: json['kind'] as String,
    subject: json['subject'] as String,
    reason: json['reason'] as String,
    depends: json['depends'] == null ? const [] : [for (final item0 in json['depends'] as List<dynamic>) item0 as String],
  );
}

typedef WireStationBoardStationsQueue = WireBoardQueueEntry;

/// The `WireStationBoardStationsSourcePolls` shape.
class WireStationBoardStationsSourcePolls {
  const WireStationBoardStationsSourcePolls({
    required this.operationId,
    required this.source,
    required this.state,
    required this.every,
    this.lastStarted,
    this.lastCompleted,
    this.lastOk,
    this.deferredUntil,
    this.cursorUpdated,
    this.failed,
  });

  /// The Operation the Source is of.
  final String operationId;

  /// The Source's name in it.
  final String source;

  /// `never_ran`, `running`, `ok` or `failed`.
  final String state;

  /// The interval between polls, in seconds.
  final double every;

  /// When the last poll began, as Unix seconds; absent when none has.
  final double? lastStarted;

  /// When a poll last finished, failed or not, as Unix seconds; absent when none has.
  final double? lastCompleted;

  /// When a poll last succeeded, as Unix seconds; absent when none has.
  final double? lastOk;

  /// When it is polled next, as Unix seconds, while its tracker's rate limit holds it back.
  final double? deferredUntil;

  /// When how far it was read last moved, as Unix seconds.
  final double? cursorUpdated;

  /// How the last finished poll failed, when it did.
  final WireStationBoardStationsSourcePollsFailed? failed;

  factory WireStationBoardStationsSourcePolls.fromJson(Map<String, dynamic> json) => WireStationBoardStationsSourcePolls(
    operationId: json['operation_id'] as String,
    source: json['source'] as String,
    state: json['state'] as String,
    every: (json['every'] as num).toDouble(),
    lastStarted: json['last_started'] == null ? null : (json['last_started'] as num).toDouble(),
    lastCompleted: json['last_completed'] == null ? null : (json['last_completed'] as num).toDouble(),
    lastOk: json['last_ok'] == null ? null : (json['last_ok'] as num).toDouble(),
    deferredUntil: json['deferred_until'] == null ? null : (json['deferred_until'] as num).toDouble(),
    cursorUpdated: json['cursor_updated'] == null ? null : (json['cursor_updated'] as num).toDouble(),
    failed: json['failed'] == null ? null : WireStationBoardStationsSourcePollsFailed.fromJson(json['failed'] as Map<String, dynamic>),
  );
}

/// How the last finished poll failed, when it did.
class WireStationBoardStationsSourcePollsFailed {
  const WireStationBoardStationsSourcePollsFailed({
    required this.step,
    this.error,
  });

  /// The step it failed at: `build`, `cursor`, `fetch`, `deliver` or `cursor-store`.
  final String step;

  /// What it said, on one bounded line; only for a person who reads the Station, since a tracker may name an address in it.
  final String? error;

  factory WireStationBoardStationsSourcePollsFailed.fromJson(Map<String, dynamic> json) => WireStationBoardStationsSourcePollsFailed(
    step: json['step'] as String,
    error: json['error'] == null ? null : json['error'] as String,
  );
}

/// Set while a person or a deploy has said the Station is stopped on purpose: until when, by whom and why. Nobody is woken for its silence until then; the mark is shown wherever the Station is, since it hides a fault if it is forgotten.
class WireStationBoardStationsStopped {
  const WireStationBoardStationsStopped({
    required this.until,
    required this.reason,
    required this.by,
    required this.at,
  });

  /// When the mark ends by itself, as Unix seconds of the Registry's clock.
  final double until;

  /// Why the Station is stopped.
  final String reason;

  /// Who said so.
  final String by;

  /// When it was said, as Unix seconds of the Registry's clock.
  final double at;

  factory WireStationBoardStationsStopped.fromJson(Map<String, dynamic> json) => WireStationBoardStationsStopped(
    until: (json['until'] as num).toDouble(),
    reason: json['reason'] as String,
    by: json['by'] as String,
    at: (json['at'] as num).toDouble(),
  );
}

typedef WireStationBoardGatewayDegraded = WireStationBoardStationsDegraded;

typedef WireStationBoardGatewaySettings = WireStationBoardStationsSettings;

typedef WireStationBoardOperations = WireBoardOperation;
