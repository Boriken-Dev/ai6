// The pages of a Station: its Theaters, its settings and the audit.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

class AuditEntrySummary {
  const AuditEntrySummary({
    required this.id,
    required this.actor,
    required this.action,
    required this.operation,
    this.resource,
    required this.target,
    required this.at,
    this.actorName,
  });

  final String id;
  final String actor;
  final String action;
  final String operation;
  final String? resource;
  final String target;
  final double at;

  /// The name of the person who acted, when the gateway has seen them sign in.
  final String? actorName;

  factory AuditEntrySummary.fromJson(Map<String, dynamic> json) =>
      AuditEntrySummary(
        id: json['id'] as String,
        actor: json['actor'] as String,
        action: json['action'] as String,
        operation: json['operation'] as String,
        resource: json['resource'] as String?,
        target: json['target'] as String,
        at: (json['at'] as num).toDouble(),
        actorName: json['actor_name'] as String?,
      );
}

class _StationSettingsPageState extends State<StationSettingsPage> {
  final _capacity = TextEditingController();
  final _minFreeMemory = TextEditingController();
  final _maxCpu = TextEditingController();
  String? _stationId;
  Future<StationSettingsSummary>? _settings;
  bool _saving = false;

  List<String> get _stations => widget.board.demo
      ? const ['station-control-01']
      : widget.board.readableStations;

  /// The route's Station, else the first that can run Missions among those whose settings
  /// this person may read: a control-only Station has no execution to set.
  String? get _routeStation =>
      widget.route['station_id'] ??
      _stations.where(_runsMissions).firstOrNull ??
      _stations.firstOrNull;

  bool _runsMissions(String stationId) =>
      widget.board.stationBoard.stations.any(
        (station) =>
            station.stationId == stationId &&
            station.roles.contains('execution'),
      );

  @override
  void initState() {
    super.initState();
    final station = _routeStation;
    if (station != null && _stations.contains(station)) _load(station);
  }

  @override
  void didUpdateWidget(StationSettingsPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    final station = _routeStation;
    if (station != _stationId &&
        station != null &&
        _stations.contains(station)) {
      _load(station);
    }
  }

  @override
  void dispose() {
    _capacity.dispose();
    _minFreeMemory.dispose();
    _maxCpu.dispose();
    super.dispose();
  }

  void _selectStation(String? stationId) {
    if (stationId == null) return;
    widget.onRoute(
      widget.route.without('theater_id').withField('station_id', stationId),
    );
  }

  void _load(String stationId) {
    final settings = widget.board.loadStationSettings(stationId);
    setState(() {
      _stationId = stationId;
      _settings = settings;
    });
    unawaited(
      settings.then((value) {
        if (mounted && _stationId == stationId) {
          _capacity.text = '${value.maxConcurrentMissions}';
          _minFreeMemory.text = '${value.minFreeMemoryMb}';
          _maxCpu.text = '${value.maxCpuPercent}';
        }
      }),
    );
  }

  Future<void> _save() async {
    final stationId = _stationId;
    final capacity = int.tryParse(_capacity.text.trim());
    final minFreeMemory = int.tryParse(_minFreeMemory.text.trim());
    final maxCpu = int.tryParse(_maxCpu.text.trim());
    String? problem;
    if (capacity == null || capacity < 1 || capacity > 1024) {
      problem = 'Mission capacity must be from 1 to 1,024.';
    } else if (minFreeMemory == null || minFreeMemory < 0) {
      problem = 'Minimum free memory must be a whole number of MiB, 0 or more.';
    } else if (maxCpu == null || maxCpu < 0 || maxCpu > 100) {
      problem = 'Maximum CPU must be a whole percent from 0 to 100.';
    }
    if (stationId == null || problem != null) {
      OoNotice.of(context).error(problem ?? 'Choose a Station.');
      return;
    }
    setState(() => _saving = true);
    try {
      await widget.board.saveStationSettings(
        stationId,
        capacity!,
        minFreeMemoryMb: minFreeMemory,
        maxCpuPercent: maxCpu,
      );
      if (!mounted) return;
      setState(() => _settings = widget.board.loadStationSettings(stationId));
      OoNotice.of(context).show('Station settings saved.');
    } on Object catch (error) {
      if (mounted) {
        OoNotice.of(context).error(error.toString());
      }
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final stations = _stations;
    if (stations.isEmpty) {
      return const Center(child: Text('No Stations grant settings access.'));
    }
    final station = _routeStation;
    if (station != null && !stations.contains(station)) {
      return Center(
        child: Text(
          'Station $station does not grant this account settings access.',
        ),
      );
    }
    return Padding(
      padding: const EdgeInsets.all(24),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (!widget.embedded) ...[
            ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 420),
              child: DropdownButtonFormField<String>(
                // Keyed so that a route change replaces the field's first value.
                key: ValueKey(_stationId),
                initialValue: _stationId,
                decoration: const InputDecoration(labelText: 'Station'),
                items: [
                  for (final station in stations)
                    DropdownMenuItem(value: station, child: Text(station)),
                ],
                onChanged: _selectStation,
              ),
            ),
            const SizedBox(height: 20),
          ],
          Expanded(
            child: FutureBuilder<StationSettingsSummary>(
              future: _settings,
              builder: (context, snapshot) {
                if (snapshot.hasError) {
                  return const Center(
                    child: Text('Station settings are unavailable.'),
                  );
                }
                if (!snapshot.hasData) {
                  return const Center(child: CircularProgressIndicator());
                }
                final settings = snapshot.requireData;
                final board = widget.board.stationBoard;
                final reported = [
                  board.stations
                      .where((item) => item.stationId == settings.stationId)
                      .firstOrNull
                      ?.settings,
                  board.gatewaySettings,
                ].nonNulls.where((status) => !status.isEmpty).toList();
                final canConfigure =
                    !widget.board.demo &&
                    settings.executionEnabled &&
                    widget.board.canConfigureStation(settings.stationId);
                return ListView(
                  children: [
                    for (final status in reported) ...[
                      SettingsFindings.status(status),
                      const SizedBox(height: 20),
                    ],
                    Text(
                      'Execution',
                      style: Theme.of(context).textTheme.titleMedium,
                    ),
                    const SizedBox(height: 6),
                    if (!settings.executionEnabled)
                      const Text(
                        'Execution unavailable on this Station: it does not have the '
                        'execution role, so it runs no Missions and has no capacity to set.',
                        key: Key('station-execution-unavailable'),
                      )
                    else ...[
                      Text(
                        settings.configured
                            ? 'Configured through Outer Office. Changes apply to new Missions.'
                            : 'Current Station value. Save to establish an authorized live setting.',
                      ),
                      const SizedBox(height: 16),
                      ConstrainedBox(
                        constraints: const BoxConstraints(maxWidth: 320),
                        child: TextField(
                          key: const Key('station-capacity'),
                          controller: _capacity,
                          enabled: canConfigure && !_saving,
                          keyboardType: TextInputType.number,
                          decoration: const InputDecoration(
                            labelText: 'Maximum concurrent Missions',
                            helperText: 'Allowed range: 1–1,024',
                          ),
                        ),
                      ),
                    ],
                    const SizedBox(height: 20),
                    Text(
                      'Resource limits',
                      style: Theme.of(context).textTheme.titleMedium,
                    ),
                    const SizedBox(height: 6),
                    const Text(
                      'The Station and its Theaters take no new Missions with less free '
                      'memory or a busier CPU than this.',
                    ),
                    const SizedBox(height: 16),
                    ConstrainedBox(
                      constraints: const BoxConstraints(maxWidth: 320),
                      child: TextField(
                        key: const Key('station-min-free-memory'),
                        controller: _minFreeMemory,
                        enabled: canConfigure && !_saving,
                        keyboardType: TextInputType.number,
                        decoration: InputDecoration(
                          labelText: 'Minimum free memory (MiB)',
                          helperText:
                              'Default ${StationSettingsSummary.defaultMinFreeMemoryMb}; '
                              '0 turns the floor off',
                        ),
                      ),
                    ),
                    const SizedBox(height: 16),
                    ConstrainedBox(
                      constraints: const BoxConstraints(maxWidth: 320),
                      child: TextField(
                        key: const Key('station-max-cpu'),
                        controller: _maxCpu,
                        enabled: canConfigure && !_saving,
                        keyboardType: TextInputType.number,
                        decoration: InputDecoration(
                          labelText: 'Maximum CPU (%)',
                          helperText:
                              'Default ${StationSettingsSummary.defaultMaxCpuPercent}; '
                              '0–100, 100 turns the ceiling off',
                        ),
                      ),
                    ),
                    const SizedBox(height: 12),
                    if (canConfigure)
                      Align(
                        alignment: Alignment.centerLeft,
                        child: FilledButton.icon(
                          onPressed: _saving ? null : _save,
                          icon: const Icon(Icons.save_outlined),
                          label: Text(_saving ? 'Saving…' : 'Save settings'),
                        ),
                      ),
                    if (!widget.board.demo &&
                        widget.board.canReadRecords('station')) ...[
                      const SizedBox(height: 28),
                      Text(
                        'All settings',
                        style: Theme.of(context).textTheme.titleMedium,
                      ),
                      const SizedBox(height: 6),
                      const Text(
                        'Every runtime setting of a Station: limits, timeouts, scheduling, '
                        'vetting and the rest. Global defaults are read by every Station; '
                        'a Station\'s own settings win for that Station only.',
                      ),
                      const SizedBox(height: 12),
                      Wrap(
                        spacing: 12,
                        runSpacing: 8,
                        children: [
                          OutlinedButton.icon(
                            key: const Key('station-record-own'),
                            onPressed: () =>
                                unawaited(_editRecord(settings.stationId)),
                            icon: const Icon(Icons.tune),
                            label: Text(
                              widget.board.canManageRecords('station')
                                  ? 'Edit ${settings.stationId}\'s settings'
                                  : 'View ${settings.stationId}\'s settings',
                            ),
                          ),
                          OutlinedButton.icon(
                            key: const Key('station-record-global'),
                            onPressed: () => unawaited(_editRecord(null)),
                            icon: const Icon(Icons.public),
                            label: const Text('Global defaults'),
                          ),
                        ],
                      ),
                    ],
                    if (widget.board.demo) const DemoBanner(),
                  ],
                );
              },
            ),
          ),
        ],
      ),
    );
  }

  /// Opens the `station` record: the Station's own, or the global one every Station reads.
  Future<void> _editRecord(String? station) async {
    final board = widget.board;
    String? key;
    try {
      final records = await board.loadRoster('station', station: station);
      if (records.records.isNotEmpty) key = records.records.first.key;
    } on StateError catch (error) {
      if (mounted) {
        OoNotice.of(context).error(error.message);
      }
      return;
    }
    if (!mounted) return;
    await showRecordEditor(
      context,
      board: board,
      kind: 'station',
      recordKey: key,
      station: station,
    );
  }
}

/// Where an audit record happened, as a name that opens it when it is a Station or Operation.
(String, OoRoute?) auditPlace(AuditEntrySummary record) {
  final resource = record.resource;
  if (resource == null) {
    return (
      'Operation ${OperationNames.of(record.operation)}',
      OoLinkTo.operation(record.operation),
    );
  }
  if (resource.startsWith('operation:')) {
    final id = resource.substring('operation:'.length);
    return ('Operation ${OperationNames.of(id)}', OoLinkTo.operation(id));
  }
  return resource.startsWith('station:')
      ? (
          'Station ${resource.substring('station:'.length)}',
          OoLinkTo.station(resource.substring('station:'.length)),
        )
      : (resource, null);
}

/// Asks the gateway where a Mission for an Operation would run and shows the
/// reason for every Station, Theater or Agent it would not.
class PlacementPanel extends StatefulWidget {
  const PlacementPanel({required this.board, this.initialOperation, super.key});

  final MissionBoard board;
  final String? initialOperation;

  @override
  State<PlacementPanel> createState() => _PlacementPanelState();
}

class _PlacementPanelState extends State<PlacementPanel> {
  String? _operationId;
  Future<PlacementPreview>? _preview;

  @override
  void initState() {
    super.initState();
    if (widget.initialOperation case final operation?) {
      _operationId = operation;
      _preview = widget.board.loadPlacementPreview(operation);
    }
  }

  @override
  Widget build(BuildContext context) {
    final operations = widget.board.previewOperations;
    final selected = operations.contains(_operationId)
        ? _operationId
        : operations.firstOrNull;
    return Padding(
      padding: const EdgeInsets.fromLTRB(24, 8, 24, 8),
      child: Card(
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                'PLACEMENT PREVIEW',
                style: Theme.of(context).textTheme.labelMedium?.copyWith(
                  letterSpacing: 2.4,
                  color: OoTokens.of(context).accent,
                ),
              ),
              const SizedBox(height: 10),
              Wrap(
                spacing: 12,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  DropdownButton<String>(
                    value: selected,
                    items: [
                      for (final operation in operations)
                        DropdownMenuItem(
                          value: operation,
                          child: Text(OperationNames.of(operation)),
                        ),
                    ],
                    onChanged: (value) => setState(() {
                      _operationId = value;
                      _preview = null;
                    }),
                  ),
                  FilledButton.tonalIcon(
                    onPressed: selected == null
                        ? null
                        : () => setState(() {
                            _operationId = selected;
                            _preview = widget.board.loadPlacementPreview(
                              selected,
                            );
                          }),
                    icon: const Icon(Icons.alt_route),
                    label: const Text('Preview placement'),
                  ),
                ],
              ),
              if (_preview != null)
                FutureBuilder<PlacementPreview>(
                  future: _preview,
                  builder: (context, snapshot) {
                    if (snapshot.hasError) {
                      return const Padding(
                        padding: EdgeInsets.only(top: 10),
                        child: Text('The gateway could not preview placement.'),
                      );
                    }
                    final preview = snapshot.data;
                    if (preview == null) {
                      return const Padding(
                        padding: EdgeInsets.only(top: 10),
                        child: LinearProgressIndicator(),
                      );
                    }
                    return _PlacementResult(preview: preview);
                  },
                ),
            ],
          ),
        ),
      ),
    );
  }
}

class _PlacementResult extends StatelessWidget {
  const _PlacementResult({required this.preview});

  final PlacementPreview preview;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: 10),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          preview.choices.isEmpty
              ? 'No place can run this Operation now.'
              : 'Would run on, best first',
          style: Theme.of(context).textTheme.titleSmall,
        ),
        for (final choice in preview.choices)
          OoLinkLine([
            (choice.station, OoLinkTo.station(choice.station)),
            (choice.theater, OoLinkTo.theater(choice.station, choice.theater)),
            (
              choice.agent,
              OoLinkTo.agent(choice.agent, operation: preview.operationId),
            ),
            if (choice.mode != 'field') (choice.mode, null),
            ('score ${choice.score.toStringAsFixed(2)}', null),
          ], style: Theme.of(context).textTheme.bodyMedium),
        if (preview.rejections.isNotEmpty) ...[
          const SizedBox(height: 8),
          Text('Ruled out', style: Theme.of(context).textTheme.titleSmall),
          for (final rejection in preview.rejections)
            Wrap(
              children: [
                if (rejection.station case final station?)
                  OoLink(
                    '${rejection.subject}: ',
                    route: OoLinkTo.station(station),
                  )
                else
                  Text('${rejection.subject}: '),
                OoInline(localTimes(rejection.reason)),
              ],
            ),
        ],
        const SizedBox(height: 6),
        Text(
          'Policy from ${preview.policyStation}',
          style: Theme.of(context).textTheme.bodySmall,
        ),
      ],
    ),
  );
}
