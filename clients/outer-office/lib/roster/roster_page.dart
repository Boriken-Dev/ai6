import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../forms/form_model.dart';
import '../shell/oo_notices.dart';
import 'config_status.dart';
import 'demo_records.dart';
import 'record_summary.dart';
import '../main.dart';
import '../settings/settings_status.dart';
import '../wire/station.g.dart';
import 'found_libraries.dart';
import 'secret_values.dart';
import 'record_editor.dart';
import '../widgets/oo_inline.dart';
import '../wire/vocabularies.dart';
import '../widgets/oo_phone.dart';
import '../theme/oo_icon.dart';

import 'package:caney/shell.dart'
    show BriefCard, HintButton, ItemBrief, ToolButton;

import '../widgets/oo_list_bar.dart';

/// The roster revision a Station runs, what it refused and which changed files wait for a
/// restart, as it reported them at check-in.
@immutable
class StationConfigStatus {
  const StationConfigStatus({
    this.revision,
    this.refused = const [],
    this.needsRestart = const [],
  });

  /// In decimal: a revision can pass what a JSON number holds exactly.
  final String? revision;
  final List<String> refused;
  final List<String> needsRestart;

  factory StationConfigStatus.fromWire(WireStationBoardStationsConfig wire) =>
      StationConfigStatus(
        revision: wire.revision,
        refused: wire.refused,
        needsRestart: wire.needsRestart,
      );
}

/// One roster record: its key, its definition, the keys of its configuration table, and the
/// revision a save of it names.
@immutable
class RosterRecord {
  const RosterRecord({
    required this.key,
    required this.definition,
    this.revision = '0',
    this.settingsDiffer = const [],
  });

  final String key;
  final Map<String, dynamic> definition;
  final String revision;
  final List<String> settingsDiffer;

  factory RosterRecord.fromJson(Map<String, dynamic> json) => RosterRecord(
    key: json['key'] as String,
    definition: json['definition'] as Map<String, dynamic>,
    revision: json['revision'] as String? ?? '0',
    settingsDiffer: ((json['settings_differ'] as List<dynamic>?) ?? const [])
        .cast<String>(),
  );
}

/// The records of one kind at one roster revision.
@immutable
class RosterRecords {
  const RosterRecords({
    required this.kind,
    required this.revision,
    required this.writable,
    required this.records,
  });

  final String kind;
  final String revision;

  /// Whether the roster takes edits; a configuration directory is edited by hand.
  final bool writable;
  final List<RosterRecord> records;

  factory RosterRecords.fromJson(Map<String, dynamic> json) => RosterRecords(
    kind: json['kind'] as String,
    revision: json['revision'] as String,
    writable: json['writable'] as bool,
    records: [
      for (final record in json['records'] as List<dynamic>)
        RosterRecord.fromJson(record as Map<String, dynamic>),
    ],
  );

  /// Sample records for the preview build, which refuses every change ([demoRecords]).
  factory RosterRecords.demo(String kind) => RosterRecords(
    kind: kind,
    revision: '12',
    writable: true,
    records: demoRecords(kind),
  );
}

/// The source refused a roster change: the roster it would leave is not acceptable.
class RosterRefused implements Exception {
  const RosterRefused(this.reason, {this.findings = const []});

  /// The sentence naming the policy, layer and rule that refused it.
  final String reason;

  /// The values the refusal judged.
  final List<SettingFinding> findings;

  factory RosterRefused.fromJson(Map<String, dynamic> json) => RosterRefused(
    json['refused'] as String,
    findings: SettingFinding.listFromJson(json['findings']),
  );

  @override
  String toString() => reason;
}

/// The gateway held a change back: the record would be outside the policy in force in a way it
/// is not now, or saving it approves what stood in it. Sending it again with the confirmation and
/// [approves] stores it.
class RosterHeld implements Exception {
  const RosterHeld({
    this.findings = const [],
    this.changes = const [],
    this.approves,
  });

  /// The new values outside the policy.
  final List<SettingFinding> findings;

  /// What the change does, in the gateway's words.
  final List<String> changes;

  /// The digest of what [changes] says the save approves: a yes counts for that and nothing else.
  final String? approves;
}

/// An accepted roster change: the revision it moved to, the values of the stored record outside
/// the policy in force and what the change did.
@immutable
class RosterChange {
  const RosterChange({
    required this.revision,
    this.findings = const [],
    this.changes = const [],
  });

  /// In decimal.
  final String revision;
  final List<SettingFinding> findings;
  final List<String> changes;

  factory RosterChange.fromJson(Map<String, dynamic> json) => RosterChange(
    revision: json['revision'] as String,
    findings: SettingFinding.listFromJson(json['findings']),
    changes: ((json['changes'] as List<dynamic>?) ?? const []).cast<String>(),
  );
}

/// A single configuration family's records and the shared editor.
class ConfigurationRecords extends StatefulWidget {
  const ConfigurationRecords({
    required this.board,
    required this.kind,
    required this.label,
    this.recordKey,
    this.station,
    this.onClearKey,
    this.onStation,
    super.key,
  });

  final MissionBoard board;
  final String kind;
  final String label;
  final String? recordKey;
  final String? station;
  final VoidCallback? onClearKey;
  final ValueChanged<String?>? onStation;

  @override
  State<ConfigurationRecords> createState() => _ConfigurationRecordsState();
}

class _ConfigurationRecordsState extends State<ConfigurationRecords> {
  RosterRecords? _records;
  RecordFormSpec? _spec;
  String? _error;
  bool _loading = false;

  /// The Station whose own records are shown; null shows the global ones every Station reads.
  String? _station;

  /// How many records of this kind each Station has of its own, once read.
  Map<String, int> _overrides = const {};

  @override
  void initState() {
    super.initState();
    _station = widget.station;
    unawaited(_load());
  }

  @override
  void didUpdateWidget(ConfigurationRecords oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.kind != widget.kind ||
        oldWidget.station != widget.station ||
        oldWidget.board != widget.board) {
      setState(() {
        _records = null;
        _spec = null;
        _station = widget.station;
        _overrides = const {};
      });
      unawaited(_load());
    }
  }

  Future<void> _load() async {
    if (!widget.board.canReadRecords(widget.kind)) return;
    final kind = widget.kind;
    final station = _station;
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final records = await widget.board.loadRoster(kind, station: station);
      if (!mounted || kind != widget.kind || station != _station) return;
      setState(() {
        _records = records;
        _error = null;
      });
      await _loadSpec(kind);
      unawaited(_loadOverrides(kind));
    } on StateError catch (error) {
      if (mounted && kind == widget.kind && station == _station) {
        setState(() => _error = error.message);
      }
    } finally {
      if (mounted && kind == widget.kind && station == _station) {
        setState(() => _loading = false);
      }
    }
  }

  /// Whether this kind may be set for one Station.
  bool get _scoped =>
      Vocabularies.current.stationRecordKinds.contains(widget.kind);

  /// The Stations the scope can name: those that have checked in.
  List<String> get _stationIds => [
    for (final station in widget.board.stationBoard.stations) station.stationId,
  ];

  /// Reads how many records of the kind each Station has of its own.
  Future<void> _loadOverrides(String kind) async {
    if (!Vocabularies.current.stationRecordKinds.contains(kind)) return;
    final counts = <String, int>{};
    await Future.wait([
      for (final id in _stationIds)
        widget.board
            .loadRoster(kind, station: id)
            .then<void>(
              (records) => counts[id] = records.records.length,
              onError: (_) {},
            ),
    ]);
    if (mounted && kind == widget.kind) setState(() => _overrides = counts);
  }

  void _chooseScope(String? station) {
    if (station == _station) return;
    if (widget.onStation case final change?) {
      change(station);
      return;
    }
    setState(() {
      _station = station;
      _records = null;
    });
    unawaited(_load());
  }

  /// The scopes to choose from. A link may name a Station the board has not listed (yet); it
  /// stays choosable.
  List<(String?, String)> get _scopes => [
    (null, 'Global defaults (all Stations)'),
    for (final id in {..._stationIds, ?_station})
      (
        id,
        _overrides[id] == null
            ? 'Station $id'
            : 'Station $id (${_overrides[id]} '
                  '${_overrides[id] == 1 ? 'override' : 'overrides'})',
      ),
  ];

  /// The choice between the global records and one Station's own.
  Widget _scopePicker() => ConstrainedBox(
    constraints: const BoxConstraints(maxWidth: 280),
    child: DropdownButton<String?>(
      key: const Key('roster-scope'),
      isExpanded: true,
      value: _station,
      items: [
        for (final (id, label) in _scopes)
          DropdownMenuItem<String?>(value: id, child: Text(label)),
      ],
      onChanged: _chooseScope,
    ),
  );

  /// The form of this kind, which rows are summarized by; without it they say how much they
  /// hold.
  Future<void> _loadSpec(String kind) async {
    try {
      final spec = await widget.board.loadRecordForm(kind);
      if (mounted && kind == widget.kind) setState(() => _spec = spec);
    } on Object {
      if (mounted && kind == widget.kind) setState(() => _spec = null);
    }
  }

  String _summary(RosterRecord record) {
    final spec = _spec;
    if (spec != null) {
      final lines = summaryOf(spec.schema, record.definition);
      if (lines.isNotEmpty) return lines.join(' · ');
    }
    final count = record.definition.length;
    return count == 0
        ? 'Every setting at its default'
        : '$count setting${count == 1 ? '' : 's'}';
  }

  void _say(String text) {
    OoNotice.of(context).show(text);
  }

  Future<void> _edit(RosterRecord? record) async {
    final change = await showRecordEditor(
      context,
      board: widget.board,
      kind: widget.kind,
      recordKey: record?.key,
      station: _station,
    );
    if (change == null || !mounted) return;
    _say(
      'Saved as roster revision ${change.revision}; each Station takes it up at its next poll.',
    );
    await _load();
  }

  Future<void> _showConfiguration(RosterRecord record) async {
    final spec = _spec ?? await widget.board.loadRecordForm(widget.kind);
    if (!mounted) return;
    await showRecordConfiguration(
      context,
      kind: widget.kind,
      recordKey: record.key,
      definition: record.definition,
      schema: FieldSchema(spec.schema),
      singleton: spec.fixedKey != null,
    );
  }

  Future<void> _delete(RosterRecord record) async {
    try {
      final change = await confirmRemoveRecord(
        context,
        board: widget.board,
        kind: widget.kind,
        recordKey: record.key,
        revision: record.revision,
        station: _station,
      );
      if (change == null || !mounted) return;
      _say('Removed; roster revision ${change.revision}.');
      await _load();
    } on RosterRefused catch (refused) {
      if (mounted) _say('Refused: ${refused.reason}');
    } on RosterChanged {
      if (mounted) {
        _say('Someone changed this record meanwhile; nothing was removed.');
        await _load();
      }
    } on Object catch (error) {
      if (mounted) _say(error is StateError ? error.message : error.toString());
    }
  }

  /// Whether the state of the records needs a person: a Station refused them, waits for a restart,
  /// or they cannot be changed here.
  bool _troubled(RosterRecords records) =>
      !records.writable ||
      widget.board.stationBoard.stations.any(
        (station) =>
            (_station == null || station.stationId == _station) &&
            ((station.config?.refused.isNotEmpty ?? false) ||
                (station.config?.needsRestart.isNotEmpty ?? false)),
      );

  Widget _recordCard(RosterRecord record, bool canEdit) {
    final actions = Wrap(
      children: [
        IconButton(
          tooltip: 'As configuration: ${record.key}',
          onPressed: () => unawaited(_showConfiguration(record)),
          icon: const Icon(Icons.description_outlined),
        ),
        if (canEdit) ...[
          IconButton(
            tooltip: 'Edit ${record.key}',
            onPressed: () => unawaited(_edit(record)),
            icon: const Icon(Icons.edit_outlined),
          ),
          IconButton(
            tooltip: 'Remove ${record.key}',
            onPressed: () => unawaited(_delete(record)),
            icon: const Icon(Icons.delete_outline),
          ),
        ],
      ],
    );
    final summary = _summary(record);
    return BriefCard(
      id: 'roster-${widget.kind}-${_station ?? ''}-${record.key}',
      startsOpen: widget.recordKey != null,
      brief: ItemBrief(name: record.key, rest: [summary]),
      onOpen: canEdit ? () => unawaited(_edit(record)) : null,
      wide: Card(
        child: ListTile(
          title: Text(record.key),
          subtitle: Text(summary, maxLines: 3, overflow: TextOverflow.ellipsis),
          trailing: actions,
        ),
      ),
      footer: actions,
      child: Text(summary),
    );
  }

  @override
  Widget build(BuildContext context) {
    final records = _records;
    final key = widget.recordKey;
    final shown = [
      for (final record in records?.records ?? const <RosterRecord>[])
        if (key == null || record.key == key) record,
    ];
    final settingsDiffer = shown
        .expand((record) => record.settingsDiffer)
        .toList();
    final canEdit =
        widget.board.canManageRecords(widget.kind) &&
        (records?.writable ?? false);
    if (!widget.board.canReadRecords(widget.kind)) {
      return Center(child: Text('This account may not read ${widget.label}.'));
    }
    final canAdd =
        canEdit && (_spec?.fixedKey == null || records!.records.isEmpty);
    final phone = onPhone(context);
    ConfigStatusBanner banner(RosterRecords records) => ConfigStatusBanner(
      revision: records.revision,
      writable: records.writable,
      stations: widget.board.stationBoard.stations,
      station: _station,
    );
    final untroubled = records != null && !_troubled(records) ? records : null;
    final panels = [
      if (widget.kind == 'secrets' &&
          !widget.board.demo &&
          widget.board.canReadRecords('secrets'))
        SecretValuesPanel(board: widget.board),
      if (settingsDiffer.isNotEmpty)
        Padding(
          padding: const EdgeInsets.fromLTRB(24, 8, 24, 0),
          child: _SettingsDiffer(settingsDiffer),
        ),
    ];
    return OoListPage(
      action: canAdd
          ? (
              label: 'Add',
              icon: Icons.add,
              onPressed: () => unawaited(_edit(null)),
            )
          : null,
      bar: OoListBar<void>(
        count: _station == null ? '' : 'Station $_station',
        tools: [
          if (_scoped)
            if (phone)
              PopupMenuButton<String>(
                key: const Key('roster-scope'),
                tooltip: 'Global or one Station',
                icon: const OoIcon(OoIconName.stations),
                onSelected: (value) =>
                    _chooseScope(value.isEmpty ? null : value),
                itemBuilder: (context) => [
                  for (final (id, label) in _scopes)
                    CheckedPopupMenuItem(
                      value: id ?? '',
                      checked: id == _station,
                      child: Text(label),
                    ),
                ],
              )
            else
              _scopePicker(),
          if (widget.recordKey != null && widget.onClearKey != null)
            TextButton(
              onPressed: widget.onClearKey,
              child: const Text('All records'),
            ),
          if (phone && untroubled != null)
            HintButton(
              about: 'these records',
              text: withoutBackticks(banner(untroubled).words),
            ),
          ToolButton(
            icon: Icons.refresh,
            tooltip: 'Refresh the roster',
            onPressed: () => unawaited(_load()),
          ),
        ],
      ),
      notes: [
        if (records != null && (!phone || untroubled == null))
          Padding(
            padding: EdgeInsets.symmetric(horizontal: phone ? 12 : 24),
            child: banner(records),
          ),
        if (_error case final error?)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 24),
            child: OoInline(error),
          ),
        if (widget.kind == 'plugins')
          FoundLibrariesPanel(
            board: widget.board,
            onApproved: () => unawaited(_load()),
          ),
        if (!phone) ...panels,
      ],
      body: (context) => switch (records) {
        null => Center(
          child: _loading
              ? const CircularProgressIndicator()
              : const Text('The roster is unavailable.'),
        ),
        RosterRecords(records: []) when phone && panels.isNotEmpty => ListView(
          padding: ooListPadding(context),
          children: panels,
        ),
        RosterRecords(records: []) => Center(
          child: Text(
            _station == null
                ? 'No records of this kind.'
                : 'Station $_station has no records of its own of this kind; '
                      'it reads the global ones.',
          ),
        ),
        _ when shown.isEmpty => Center(
          child: Text(
            'No record in ${widget.label} is keyed ${widget.recordKey}.',
          ),
        ),
        _ => ListView(
          padding: ooListPadding(context, wide: 16),
          children: [
            for (final record in shown) _recordCard(record, canEdit),
            if (phone) ...panels,
          ],
        ),
      },
    );
  }
}

/// The settings the stored record leaves different from their defaults, one line each, after an
/// accepted edit.
class _SettingsDiffer extends StatelessWidget {
  const _SettingsDiffer(this.lines);

  final List<String> lines;

  @override
  Widget build(BuildContext context) => Card(
    margin: EdgeInsets.zero,
    child: Padding(
      padding: const EdgeInsets.all(12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 4,
        children: [
          Text(
            'Settings that differ from the default',
            style: Theme.of(context).textTheme.titleSmall,
          ),
          for (final line in lines) OoInline(line),
        ],
      ),
    ),
  );
}
