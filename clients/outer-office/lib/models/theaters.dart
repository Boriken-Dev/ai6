// Theaters, their capabilities and where a Mission may be placed.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

/// What a Station's transport can do on a Theater.
class TheaterCapabilities {
  const TheaterCapabilities({
    this.terminal = false,
    this.run = false,
    this.files = false,
    this.forward = false,
    this.os,
    this.arch,
    this.notes = const [],
  });

  final bool terminal;
  final bool run;
  final bool files;
  final bool forward;
  final String? os;
  final String? arch;

  /// Facts the transport wants an operator to see, such as a host key to pin.
  final List<String> notes;

  factory TheaterCapabilities.fromWire(
    WireStationBoardStationsTheatersCapabilities wire,
  ) => TheaterCapabilities(
    terminal: wire.terminal ?? false,
    run: wire.run ?? false,
    files: wire.files ?? false,
    forward: wire.forward ?? false,
    os: wire.os,
    arch: wire.arch,
    notes: wire.notes,
  );

  /// The abilities that are present, then the host's platform.
  String get description {
    final can = [
      if (terminal) 'terminal',
      if (run) 'run',
      if (files) 'files',
      if (forward) 'forward',
    ];
    final platform = [os, arch].whereType<String>().join('/');
    return [
      can.isEmpty ? 'no abilities reported' : can.join(', '),
      if (platform.isNotEmpty) platform,
    ].join(' · ');
  }
}

/// A Station host's or Theater's CPUs, load and memory as last sampled. A figure that was
/// not reported is `null` and shows as unknown.
class HostResources {
  const HostResources({
    required this.sampledAt,
    this.cpus,
    this.cpuPercent,
    this.load1m,
    this.memoryTotalMb,
    this.memoryAvailableMb,
  });

  final double? cpus;
  final double? cpuPercent;
  final double? load1m;
  final int? memoryTotalMb;
  final int? memoryAvailableMb;

  /// When it was sampled, as Unix seconds.
  final int sampledAt;

  factory HostResources.fromWire(WireStationBoardStationsResources wire) =>
      HostResources(
        cpus: wire.cpus,
        cpuPercent: wire.cpuPercent,
        load1m: wire.load1m,
        memoryTotalMb: wire.memoryTotalMb,
        memoryAvailableMb: wire.memoryAvailableMb,
        sampledAt: wire.sampledAt ?? 0,
      );

  static String _number(double value) => value == value.roundToDouble()
      ? value.toStringAsFixed(0)
      : value.toStringAsFixed(1);

  static String _size(int mb) =>
      mb < 1024 ? '$mb MiB' : '${(mb / 1024).toStringAsFixed(1)} GiB';

  /// When it was sampled, as local `HH:MM:SS`.
  String get sampledTime {
    final at = DateTime.fromMillisecondsSinceEpoch(
      sampledAt * 1000,
      isUtc: true,
    ).toLocal();
    String two(int value) => value.toString().padLeft(2, '0');
    return '${two(at.hour)}:${two(at.minute)}:${two(at.second)}';
  }

  /// `8 CPUs · 23% busy · load 1.20 · 9.1 GiB free of 15.5 GiB · sampled 14:05:03`.
  String get description {
    final memory = switch ((memoryAvailableMb, memoryTotalMb)) {
      (final int free, final int total) =>
        '${_size(free)} free of ${_size(total)}',
      (null, final int total) => 'free memory unknown of ${_size(total)}',
      _ => 'memory unknown',
    };
    return [
      cpus == null ? 'CPUs unknown' : '${_number(cpus!)} CPUs',
      cpuPercent == null ? 'CPU busy unknown' : '${_number(cpuPercent!)}% busy',
      if (load1m != null) 'load ${load1m!.toStringAsFixed(2)}',
      memory,
      'sampled $sampledTime',
    ].join(' · ');
  }
}

/// The gateway answered a read with a status other than 200.
class GatewayRefused implements Exception {
  const GatewayRefused(this.statusCode, this.message);

  final int statusCode;
  final String message;

  @override
  String toString() => message;
}

/// A read the gateway refused with 403: the account lacks the action, which is not a fault.
class ReadForbidden extends StateError {
  ReadForbidden(super.message);
}

/// What reading one list from each of several Operations gave.
class _Sweep<T> {
  const _Sweep(this.items, this.asked, this.refused, this.unread);

  final List<T> items;

  /// How many Operations were read, and how many the gateway refused (403).
  final int asked;
  final int refused;

  /// The Operations that failed otherwise, each with why: not found, refused or unreachable.
  final Map<String, String> unread;

  int get failed => unread.length;
}

/// What a 409 on a control says: the gateway's own answer, which names the Run that holds the
/// Mission or says that the Run the control was for has ended.
String _conflictText(String answer) {
  final said = answer.trim();
  return said.isEmpty
      ? "The gateway refused the control: it is not for the Mission's current Run."
      : said;
}

/// The gateway answered 403 to a placement preview: the person may not see where an
/// Operation's Missions would run.
class PlacementForbidden implements Exception {
  const PlacementForbidden();

  @override
  String toString() => 'This account may not preview placement here.';
}

/// A host or sandbox a Station reaches through a transport (`local`, `ssh` or another
/// provider), with what that transport can do there.
class TheaterSummary {
  const TheaterSummary({
    required this.id,
    required this.access,
    this.host,
    this.provider,
    this.labels = const {},
    this.capabilities,
    this.agents = 'auto',
    this.egress = 'direct',
    this.harnesses = const [],
    this.unavailable,
    this.findings = const [],
    this.notices = const [],
    this.requires,
    this.report,
    this.madeFor,
    this.resources,
    this.runs = 0,
  });

  final String id;
  final String access;
  final String? host;
  final String? provider;
  final Map<String, String> labels;
  final TheaterCapabilities? capabilities;

  /// Where the harness may run: `auto`, `local` or `remote-hands`.
  final String agents;

  /// How the Theater reaches the provider's API: `direct`, `proxy`, `station` or `none`.
  final String egress;
  final List<String> harnesses;

  /// Why the Station cannot reach the Theater now, when it cannot.
  final String? unavailable;

  /// What its record is outside the policy in force.
  final List<SettingFinding> findings;

  /// Credentials found on the Theater outside AI6's leases.
  final List<SettingNotice> notices;

  /// What the Theater must have before Runs run there.
  final TheaterRequirements? requires;

  /// What the Station's last probe found there.
  final TheaterReport? report;

  /// The Mission an ephemeral Theater was made for.
  final String? madeFor;

  /// Its CPUs, load and memory as last sampled; `null` until a sample succeeds.
  final HostResources? resources;

  /// Runs the Station is running there.
  final int runs;

  /// The Theater declares requirements that are unchecked or unmet.
  bool get unfit => requires != null && (report == null || !report!.fit);

  factory TheaterSummary.fromWire(WireStationBoardStationsTheaters wire) =>
      TheaterSummary(
        id: wire.id,
        access: wire.access,
        host: wire.host,
        provider: wire.provider,
        labels: wire.labels,
        capabilities: switch (wire.capabilities) {
          final capabilities? => TheaterCapabilities.fromWire(capabilities),
          _ => null,
        },
        agents: wire.agents ?? 'auto',
        egress: wire.egress ?? 'direct',
        harnesses: wire.harnesses,
        unavailable: wire.unavailable,
        findings: wire.findings.map(SettingFinding.fromWire).toList(),
        notices: wire.notices.map(SettingNotice.fromWire).toList(),
        requires: switch (wire.requires) {
          final requires? => TheaterRequirements.fromWire(requires),
          _ => null,
        },
        report: switch (wire.report) {
          final report? => TheaterReport.fromWire(report),
          _ => null,
        },
        madeFor: wire.madeFor,
        resources: switch (wire.resources) {
          final resources? => HostResources.fromWire(resources),
          _ => null,
        },
        runs: wire.runs ?? 0,
      );

  String get description {
    final via = provider ?? host;
    final where = via == null ? access : '$access $via';
    final tags = labels.entries.map((e) => '${e.key}=${e.value}').join(', ');
    return [
      tags.isEmpty ? where : '$where · $tags',
      if (access == 'ephemeral') 'a fresh Theater is made for each Mission',
      if (madeFor != null) 'made for Mission $madeFor',
      if (unavailable != null) 'unreachable: $unavailable',
      resources?.description ?? 'resources unknown',
      if (runs > 0) '$runs running',
      if (capabilities != null) capabilities!.description,
      ...?capabilities?.notes,
      'agents $agents · egress $egress',
      if (harnesses.isNotEmpty) 'harnesses ${harnesses.join(', ')}',
      if (requires != null) 'requires ${requires!.description}',
      if (requires != null && report == null) 'requirements not checked yet',
      ...?report?.lines,
    ].join('\n');
  }
}

/// What a Theater must have before Runs run there.
class TheaterRequirements {
  const TheaterRequirements({
    this.os,
    this.harnesses = const [],
    this.tools = const [],
    this.diskMb,
  });

  final String? os;
  final List<String> harnesses;
  final List<String> tools;
  final int? diskMb;

  factory TheaterRequirements.fromWire(
    WireStationBoardStationsTheatersRequires wire,
  ) => TheaterRequirements(
    os: wire.os,
    harnesses: wire.harnesses,
    tools: wire.tools,
    diskMb: wire.diskMb,
  );

  String get description => [
    ?os,
    ...harnesses,
    ...tools,
    if (diskMb != null) '$diskMb MiB free',
  ].join(', ');
}

/// What a Station's probe found on a Theater.
class TheaterReport {
  const TheaterReport({
    this.found = const {},
    this.freeMb,
    this.unmet = const [],
    this.error,
  });

  /// Programs found, with the first line each printed for `--version`.
  final Map<String, String> found;
  final int? freeMb;

  /// Each unmet requirement as `requirement: reason`.
  final List<String> unmet;

  /// Why the probe could not finish.
  final String? error;

  bool get fit => error == null && unmet.isEmpty;

  factory TheaterReport.fromWire(WireStationBoardStationsTheatersReport wire) =>
      TheaterReport(
        found: wire.found,
        freeMb: wire.freeMb,
        unmet: [
          for (final unmet in wire.unmet)
            '${unmet.requirement}: ${unmet.reason}',
        ],
        error: wire.error,
      );

  List<String> get lines => [
    if (error != null) 'not checked: $error',
    ...unmet.map((unmet) => 'unmet: $unmet'),
    if (found.isNotEmpty)
      'found ${found.entries.map((e) => '${e.key} ${e.value}'.trim()).join(', ')}',
    if (freeMb != null) '$freeMb MiB free',
  ];
}

class PlacementChoice {
  const PlacementChoice({
    required this.station,
    required this.theater,
    required this.agent,
    required this.mode,
    required this.score,
  });

  final String station;
  final String theater;
  final String agent;

  /// `field` runs the harness on the Theater; `remote-hands` runs it on the Station and
  /// acts on the Theater through the transport.
  final String mode;

  /// How loaded the Station and Theater are, 0 (idle) to 4; `spread` prefers the lowest,
  /// `pack` the highest.
  final double score;

  factory PlacementChoice.fromJson(Map<String, dynamic> json) =>
      PlacementChoice(
        station: json['station'] as String,
        theater: json['theater'] as String,
        agent: json['agent'] as String,
        mode: json['mode'] as String,
        score: (json['score'] as num).toDouble(),
      );

  String get description =>
      '$station \u00b7 $theater \u00b7 $agent'
      '${mode == 'field' ? '' : ' \u00b7 $mode'}'
      ' \u00b7 score ${score.toStringAsFixed(2)}';
}

class PlacementRejection {
  const PlacementRejection({
    required this.reason,
    this.station,
    this.theater,
    this.agent,
  });

  final String? station;
  final String? theater;
  final String? agent;
  final String reason;

  factory PlacementRejection.fromJson(Map<String, dynamic> json) =>
      PlacementRejection(
        station: json['station'] as String?,
        theater: json['theater'] as String?,
        agent: json['agent'] as String?,
        reason: json['reason'] as String,
      );

  /// What was ruled out: the Station and Theater it names, then the Agent.
  String get subject => [
    station,
    theater,
    if (agent != null) 'Agent $agent',
  ].whereType<String>().join(' / ');
}

/// Where a Mission for an Operation would run and why each other place would not.
class PlacementPreview {
  const PlacementPreview({
    required this.operationId,
    required this.policyStation,
    required this.choices,
    required this.rejections,
  });

  final String operationId;
  final String policyStation;
  final List<PlacementChoice> choices;
  final List<PlacementRejection> rejections;

  factory PlacementPreview.fromJson(Map<String, dynamic> json) =>
      PlacementPreview(
        operationId: json['operation_id'] as String,
        policyStation: json['policy_station'] as String,
        choices: (json['choices'] as List<dynamic>)
            .map((c) => PlacementChoice.fromJson(c as Map<String, dynamic>))
            .toList(growable: false),
        rejections: (json['rejections'] as List<dynamic>)
            .map((r) => PlacementRejection.fromJson(r as Map<String, dynamic>))
            .toList(growable: false),
      );
}
