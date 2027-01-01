// What the board knows of Stations: their summary, pairing and degradation.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

class StationBoardSummary {
  const StationBoardSummary({
    required this.headquartersStation,
    required this.stations,
    this.gatewaySettings,
  });

  final String? headquartersStation;
  final List<StationSummary> stations;

  /// The settings of the gateway the board came from, judged against the policy in force.
  final SettingsStatus? gatewaySettings;

  factory StationBoardSummary.fromJson(Map<String, dynamic> json) =>
      StationBoardSummary.fromWire(WireStationBoard.fromJson(json));

  factory StationBoardSummary.fromWire(WireStationBoard wire) =>
      StationBoardSummary(
        headquartersStation: wire.headquartersStation,
        gatewaySettings: switch (wire.gatewaySettings) {
          final settings? => SettingsStatus.fromWire(settings),
          _ => null,
        },
        stations: wire.stations
            .map(StationSummary.fromWire)
            .toList(growable: false),
      );
}

class StationSummary {
  const StationSummary({
    required this.stationId,
    required this.healthy,
    required this.headquarters,
    required this.seen,
    required this.roles,
    required this.running,
    required this.capacity,
    required this.operations,
    this.handlers = const [],
    this.theaters = const [],
    this.resources,
    this.config,
    this.headOfStation,
    this.settings,
    this.degraded = const [],
    this.repositoryNotes = const {},
    this.sourcePolls = const [],
    this.stopped,
  });

  /// How the polls of each Source go, of the Operations this account reads; empty for a Station
  /// that polls none.
  final List<SourcePoll> sourcePolls;

  /// Set while the Station is off: it takes no new Mission and nobody is woken for its silence.
  final StationStopped? stopped;

  /// For each Operation it hosts whose repository address nobody gave: what it cannot check or
  /// save without one, and the address to confirm.
  final Map<String, String> repositoryNotes;

  /// What keeps the Station from being whole while it runs; empty when it is whole.
  final List<StationDegradation> degraded;

  /// The Agent handlers it has loaded.
  final List<String> handlers;

  /// Its settings judged against the policy in force; `null` from a Station that does not
  /// report them.
  final SettingsStatus? settings;

  final String stationId;
  final bool healthy;
  final bool headquarters;
  final double seen;
  final List<String> roles;
  final int running;
  final int capacity;
  final List<String> operations;
  final List<TheaterSummary> theaters;

  /// The host's CPUs, load and memory; `null` from a Station that does not report them.
  final HostResources? resources;

  /// The roster revision the Station runs and what it refused; `null` when not reported.
  final StationConfigStatus? config;

  /// The latest report its Chief of Station filed; `null` until one is filed.
  final StationLogReport? headOfStation;

  factory StationSummary.fromJson(Map<String, dynamic> json) =>
      StationSummary.fromWire(WireStationBoardStations.fromJson(json));

  factory StationSummary.fromWire(WireStationBoardStations wire) =>
      StationSummary(
        stationId: wire.stationId,
        healthy: wire.healthy,
        headquarters: wire.headquarters,
        seen: wire.seen,
        roles: wire.roles,
        running: wire.running,
        capacity: wire.capacity,
        operations: wire.operations,
        handlers: wire.handlers,
        theaters: wire.theaters
            .map(TheaterSummary.fromWire)
            .toList(growable: false),
        resources: switch (wire.resources) {
          final resources? => HostResources.fromWire(resources),
          _ => null,
        },
        config: switch (wire.config) {
          final config? => StationConfigStatus.fromWire(config),
          _ => null,
        },
        headOfStation: switch (wire.headOfStation) {
          final report? => StationLogReport.fromWire(report),
          _ => null,
        },
        settings: switch (wire.settings) {
          final settings? => SettingsStatus.fromWire(settings),
          _ => null,
        },
        degraded: wire.degraded
            .map(StationDegradation.fromWire)
            .toList(growable: false),
        repositoryNotes: wire.repositoryNotes,
        sourcePolls: wire.sourcePolls,
        stopped: switch (wire.stopped) {
          final stopped? => StationStopped.fromWire(stopped),
          _ => null,
        },
      );
}

/// How the polls of one Source go.
typedef SourcePoll = WireStationBoardStationsSourcePolls;

/// What a person or a deploy said when they turned a Station off.
class StationStopped {
  const StationStopped({
    required this.reason,
    required this.by,
    required this.at,
    this.until,
  });

  /// Unix seconds it is on again by itself; `null` until somebody turns it on.
  final double? until;

  /// Unix seconds it was turned off.
  final double at;
  final String reason;
  final String by;

  factory StationStopped.fromWire(WireStationBoardStationsStopped wire) =>
      StationStopped(
        until: wire.until,
        reason: wire.reason,
        by: wire.by,
        at: wire.at,
      );

  /// The one sentence every place says: `off until 2026-12-24 10:00:00 (UTC-04:00), by alice:
  /// deploy`, or since when it is off.
  String get description {
    final when = switch (until) {
      final until? => 'until ${ooExactTime(until)}',
      null => 'since ${ooExactTime(at)}',
    };
    return 'off $when, by $by: $reason';
  }
}

class StationPairingOptions {
  const StationPairingOptions({
    required this.invitation,
    required this.device,
    required this.pin,
    required this.pinAttempts,
  });

  final bool invitation;
  final bool device;
  final bool pin;
  final int pinAttempts;

  factory StationPairingOptions.fromJson(Map<String, dynamic> json) =>
      StationPairingOptions(
        invitation: json['invitation'] as bool? ?? false,
        device: json['device'] as bool? ?? false,
        pin: json['pin'] as bool? ?? false,
        pinAttempts: json['pin_attempts'] as int? ?? 1,
      );
}

class StationPairingSlot {
  const StationPairingSlot({
    required this.slot,
    required this.id,
    this.source,
    required this.expires,
  });

  final int slot;
  final String id;
  final String? source;
  final double expires;

  factory StationPairingSlot.fromJson(Map<String, dynamic> json) =>
      StationPairingSlot(
        slot: json['slot'] as int,
        id: json['id'] as String,
        source: json['source'] as String?,
        expires: (json['expires'] as num).toDouble(),
      );
}

class StationPairingStatus {
  const StationPairingStatus({
    required this.stationId,
    required this.listening,
    this.peerId,
    this.listen,
    required this.options,
    this.pinExpires,
    this.slots = const [],
    this.findings = const [],
  });

  final String stationId;
  final bool listening;
  final String? peerId;
  final String? listen;
  final StationPairingOptions options;
  final double? pinExpires;
  final List<StationPairingSlot> slots;
  final List<SettingFinding> findings;

  factory StationPairingStatus.fromJson(Map<String, dynamic> json) =>
      StationPairingStatus(
        stationId: json['station_id'] as String,
        listening: json['listening'] as bool? ?? false,
        peerId: json['peer_id'] as String?,
        listen: json['listen'] as String?,
        options: StationPairingOptions.fromJson(
          (json['options'] as Map<String, dynamic>?) ?? const {},
        ),
        pinExpires: (json['pin'] as Map<String, dynamic>?)?['expires'] is num
            ? ((json['pin'] as Map<String, dynamic>)['expires'] as num)
                  .toDouble()
            : null,
        slots: ((json['slots'] as List<dynamic>?) ?? const [])
            .map(
              (item) =>
                  StationPairingSlot.fromJson(item as Map<String, dynamic>),
            )
            .toList(growable: false),
        findings: SettingFinding.listFromJson(json['findings']),
      );
}

class StationPairingInvitation {
  const StationPairingInvitation({
    required this.stationId,
    required this.id,
    required this.link,
    required this.uses,
    required this.validFor,
    this.expires,
  });

  final String stationId;
  final String id;
  final String link;
  final int uses;
  final String validFor;
  final double? expires;

  factory StationPairingInvitation.fromJson(Map<String, dynamic> json) =>
      StationPairingInvitation(
        stationId: json['station_id'] as String,
        id: json['id'] as String,
        link: json['link'] as String,
        uses: json['uses'] as int? ?? 1,
        validFor: json['valid_for'] as String? ?? '1h',
        expires: (json['expires'] as num?)?.toDouble(),
      );
}

class StationPairingPin {
  const StationPairingPin({
    required this.stationId,
    required this.pin,
    required this.expires,
    required this.pinAttempts,
  });

  final String stationId;
  final String pin;
  final double expires;
  final int pinAttempts;

  factory StationPairingPin.fromJson(Map<String, dynamic> json) =>
      StationPairingPin(
        stationId: json['station_id'] as String,
        pin: json['pin'] as String,
        expires: (json['expires'] as num).toDouble(),
        pinAttempts: json['pin_attempts'] as int? ?? 1,
      );
}

class StationPairingDevice {
  const StationPairingDevice({
    required this.stationId,
    required this.id,
    this.source,
    required this.label,
    required this.expires,
  });

  final String stationId;
  final String id;
  final String? source;
  final String label;
  final double expires;

  factory StationPairingDevice.fromJson(Map<String, dynamic> json) =>
      StationPairingDevice(
        stationId: json['station_id'] as String,
        id: json['id'] as String,
        source: json['source'] as String?,
        label: json['label'] as String? ?? '',
        expires: (json['expires'] as num).toDouble(),
      );
}

/// One thing that keeps a Station from being whole: a refused library, a Source it cannot poll
/// or write to, Runs making no progress.
class StationDegradation {
  const StationDegradation({
    required this.kind,
    required this.subject,
    required this.reason,
    this.depends = const [],
  });

  /// `library`, `source-poll`, `source-write` or `sessions`.
  final String kind;

  /// The library file, the Source or the Station's Runs.
  final String subject;
  final String reason;

  /// What cannot work while it lasts.
  final List<String> depends;

  String get description =>
      '$kind $subject: $reason'
      '${depends.isEmpty ? '' : ' (needed by ${depends.join('; ')})'}';

  factory StationDegradation.fromWire(WireStationBoardStationsDegraded wire) =>
      StationDegradation(
        kind: wire.kind,
        subject: wire.subject,
        reason: wire.reason,
        depends: wire.depends,
      );
}

/// One thing a Chief of Station round found on its Station.
class StationLogFinding {
  const StationLogFinding({
    required this.kind,
    required this.severity,
    required this.text,
  });

  /// `disk`, `theater`, `safe-house`, `provider` or `other`.
  final String kind;

  /// `info`, `warning` or `critical`.
  final String severity;
  final String text;

  factory StationLogFinding.fromWire(
    WireStationBoardStationsHeadOfStationFindings wire,
  ) => StationLogFinding(
    kind: wire.kind,
    severity: wire.severity,
    text: wire.text,
  );
}

/// A report a Station's Chief of Station filed in its logbook.
class StationLogReport {
  const StationLogReport({
    required this.at,
    required this.summary,
    this.findings = const [],
    this.agent,
  });

  /// When it was filed, as Unix seconds.
  final int at;
  final String summary;
  final List<StationLogFinding> findings;
  final String? agent;

  factory StationLogReport.fromWire(
    WireStationBoardStationsHeadOfStation wire,
  ) => StationLogReport(
    at: wire.at,
    summary: wire.summary,
    findings: wire.findings
        .map(StationLogFinding.fromWire)
        .toList(growable: false),
    agent: wire.agent,
  );

  /// `Chief of Station 007 · 14:05`, in local time.
  String get heading {
    final filed = DateTime.fromMillisecondsSinceEpoch(
      at * 1000,
      isUtc: true,
    ).toLocal();
    String two(int value) => value.toString().padLeft(2, '0');
    return [
      if (agent case final agent? when agent.isNotEmpty)
        'Chief of Station $agent'
      else
        'Chief of Station',
      '${two(filed.hour)}:${two(filed.minute)}',
    ].join(' · ');
  }
}

class StationSettingsSummary {
  const StationSettingsSummary({
    required this.stationId,
    required this.maxConcurrentMissions,
    required this.configured,
    required this.executionEnabled,
    this.minFreeMemoryMb = defaultMinFreeMemoryMb,
    this.maxCpuPercent = defaultMaxCpuPercent,
  });

  /// The Station's defaults when nothing was set: below 512 MiB free or above 95% CPU it
  /// takes no new Missions.
  static const defaultMinFreeMemoryMb = 512;
  static const defaultMaxCpuPercent = 95;

  final String stationId;
  final int maxConcurrentMissions;
  final bool configured;
  final bool executionEnabled;

  /// Free memory in MiB below which the Station takes no new Missions; 0 turns it off.
  final int minFreeMemoryMb;

  /// CPU percent above which the Station takes no new Missions; 100 turns it off.
  final int maxCpuPercent;

  factory StationSettingsSummary.fromJson(Map<String, dynamic> json) =>
      StationSettingsSummary(
        stationId: json['station_id'] as String,
        maxConcurrentMissions: json['max_concurrent_missions'] as int,
        configured: json['configured'] as bool,
        executionEnabled: json['execution_enabled'] as bool,
        minFreeMemoryMb:
            json['min_free_memory_mb'] as int? ?? defaultMinFreeMemoryMb,
        maxCpuPercent: json['max_cpu_percent'] as int? ?? defaultMaxCpuPercent,
      );
}

/// Every Theater each Station reports, with what it can do and why it may not be used.
class StationTheatersTab extends StatelessWidget {
  const StationTheatersTab({
    required this.board,
    this.stationId,
    this.theaterId,
    super.key,
  });

  final StationBoardSummary board;

  /// Only this Station's Theaters, and of them only [theaterId], when given.
  final String? stationId;
  final String? theaterId;

  @override
  Widget build(BuildContext context) {
    final theaters = [
      for (final station in board.stations)
        if (stationId == null || station.stationId == stationId)
          for (final theater in station.theaters)
            if (theaterId == null || theater.id == theaterId)
              (station, theater),
    ];
    if (theaters.isEmpty) {
      return OoEmptyState(
        icon: OoIconName.theaters,
        title: switch ((stationId, theaterId)) {
          (final station?, final theater?) =>
            'Station $station reports no Theater $theater.',
          (final station?, null) => 'Station $station reports no Theater.',
          _ => 'No Station reports a Theater.',
        },
        body:
            'A Theater is where a Run runs, reached through a Station. Each Station lists '
            'its own in its `theaters` file, or in the roster.',
      );
    }
    final tokens = OoTokens.of(context);
    final muted = tokens.muted;
    return ListView.separated(
      padding: ooListPadding(context),
      itemCount: theaters.length,
      separatorBuilder: (_, _) => const SizedBox(height: 8),
      itemBuilder: (context, index) {
        final (station, theater) = theaters[index];
        final rest = Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            OoLink(
              'Station ${station.stationId}',
              route: OoLinkTo.station(station.stationId),
            ),
            OoInline(theater.description, style: TextStyle(color: muted)),
            if (theater.unavailable case final reason?)
              Text(
                'Unavailable: $reason',
                key: Key('theater-unavailable-${theater.id}'),
                style: TextStyle(color: tokens.danger),
              ),
            if (theater.findings.isNotEmpty || theater.notices.isNotEmpty)
              SettingsFindings(
                policy: theater.findings.firstOrNull?.policy ?? '',
                findings: theater.findings,
                notices: theater.notices,
              ),
          ],
        );
        return BriefCard(
          id: 'theater-${station.stationId}-${theater.id}',
          brief: ItemBrief(
            name: 'Theater ${theater.id}',
            sign: const OoIcon(OoIconName.theaters),
            wrong: theater.unavailable == null
                ? null
                : 'Unavailable: ${theater.unavailable}',
            tone: ItemTone.danger,
            rest: ['Station ${station.stationId}', theater.description],
          ),
          wide: Card(
            child: ListTile(
              leading: const OoIcon(OoIconName.theaters),
              title: Text('Theater ${theater.id}'),
              subtitle: rest,
              isThreeLine: true,
            ),
          ),
          child: rest,
        );
      },
    );
  }
}

class StationSettingsPage extends StatefulWidget {
  const StationSettingsPage({
    required this.board,
    required this.route,
    required this.onRoute,
    this.embedded = false,
    super.key,
  });

  final MissionBoard board;

  /// A Stations route: its `station_id` picks the Station.
  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;

  /// Whether a Station's hub shows it: the route's Station is the one, so there is no choice
  /// of Station.
  final bool embedded;

  @override
  State<StationSettingsPage> createState() => _StationSettingsPageState();
}
