import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../forms/form_host.dart';
import '../forms/form_tools.dart';
import '../main.dart';
import '../operations/operation_tree.dart';
import '../settings/settings_status.dart';
import '../pools/models_section.dart';
import '../shell/oo_notices.dart';
import 'changes_panel.dart';
import 'config_status.dart';
import 'form_toolbar.dart';
import 'provider_parts.dart';
import 'provider_settings.dart';
import 'record_text.dart';
import 'reported_providers.dart';
import 'roster_page.dart';
import '../widgets/oo_inline.dart';

/// A change another person made first: the record no longer has the revision read.
class RosterChanged implements Exception {
  const RosterChanged();
}

/// The kinds of record a form may name, and a person's word for one of each.
const _recordNames = {
  'operations': 'Operation',
  'agents': 'Agent',
  'roles': 'Role',
  'covers': 'Cover policy',
  'reviews': 'Review policy',
  'assistant': "Moneypenny's settings",
  'charges': 'Charge',
  'theaters': 'Theater',
  'loadouts': 'Loadout',
  'sandboxes': 'Sandbox profile',
  'mcps': 'MCP server',
  'overlays': 'Overlay',
  'secrets': 'Secret',
  'secret_providers': 'Secret provider',
  'pools': 'Account pool',
  'plugins': 'Provider library',
  'tls': 'TLS policy',
  'cables': 'Cable relay',
  'station': 'Station settings',
  'registry': 'Registry limits',
  'cache': 'Prompt cache lifetimes',
  'unex': 'Universal Exports settings',
};

const _recordFormat = 'record:';
const _reportedFormat = 'reported:';
const _usedFormat = 'used:';

/// Reads what a form of `kind` may offer: the other records, what the Stations report, and
/// any start options discovered for handlers.
Future<ChoicesFor> _choicesFor(
  MissionBoard board,
  String kind,
  String? editing,
  RecordFormSpec spec,
  ProvidersReport providers,
  List<DiscoveredModels> discoveredModels,
) async {
  final kinds = <String>{kind};
  for (final format in _formats(FieldSchema(spec.schema))) {
    if (format.startsWith(_recordFormat)) {
      kinds.add(format.substring(_recordFormat.length));
    }
  }
  final records = <String, List<RosterRecord>>{};
  await Future.wait(
    kinds.map((name) async {
      try {
        records[name] = (await board.loadRoster(name)).records;
      } on StateError {
        records[name] = const [];
      }
    }),
  );
  final stations = board.stationBoard.stations;
  return (slot) {
    final format = slot.format;
    if (format == null) return null;
    if (format.startsWith(_recordFormat)) {
      final named = format.substring(_recordFormat.length);
      // Naming a stored secret needs the right to the secrets: only who has it is offered them.
      if (named == 'secrets' && !board.canManageRecords(named)) {
        return const FieldChoices([], open: true);
      }
      final keys = [
        for (final record in records[named] ?? const []) record.key,
      ];
      if (named == kind && kind == 'operations' && editing != null) {
        return FieldChoices(
          parentChoices({
            for (final record in records[named] ?? const <RosterRecord>[])
              record.key: record.definition['parent'] as String?,
          }, editing),
        );
      }
      return FieldChoices([
        for (final key in keys)
          if (named != kind || key != editing) key,
      ], open: true);
    }
    final offered = providerChoices(providers, format);
    if (offered != null) return offered;
    final kinds = accountKindChoices(providers, format);
    if (kinds != null) return kinds;
    if (format.startsWith(_reportedFormat)) {
      final found = switch (format.substring(_reportedFormat.length)) {
        'handlers' => {for (final station in stations) ...station.handlers},
        'theaters' => {
          for (final station in stations)
            for (final theater in station.theaters) theater.id,
        },
        'stations' => {for (final station in stations) station.stationId},
        _ => const <String>{},
      };
      return FieldChoices(found.toList()..sort(), open: true);
    }
    if (format.startsWith(_usedFormat)) {
      final field = format.substring(_usedFormat.length);
      return _usedOrDiscoveredChoices(
        field,
        records[kind] ?? const <RosterRecord>[],
        discoveredModels,
        handlerNear(slot),
      );
    }
    return null;
  };
}

FieldChoices _usedOrDiscoveredChoices(
  String field,
  List<RosterRecord> records,
  List<DiscoveredModels> discoveredModels,
  String? handler,
) {
  final matching = handler == null
      ? discoveredModels
      : [
          for (final entry in discoveredModels)
            if (entry.handler == handler) entry,
        ];
  final found = <String>{};
  final labels = <String, String>{};
  if (field == 'model') {
    for (final entry in matching) {
      if (entry.options.models.value case final models?) {
        for (final model in models) {
          found.add(model.id);
          if (model.name case final name? when name != model.id) {
            labels.putIfAbsent(model.id, () => '$name (${model.id})');
          }
        }
      }
    }
  } else if (field == 'effort') {
    for (final entry in matching) {
      if (entry.options.efforts.value case final efforts?) {
        for (final effort in efforts) {
          found.add(effort.id);
        }
      }
      if (entry.options.models.value case final models?) {
        for (final model in models) {
          found.addAll(model.efforts);
        }
      }
    }
  }
  final used = <String>{};
  for (final record in records) {
    if (record.definition[field] case final String value) {
      used.add(value);
    }
    if (field == 'model' && record.definition['models'] is List<dynamic>) {
      for (final item in record.definition['models'] as List<dynamic>) {
        if (item is String) used.add(item);
      }
    }
    if (record.definition['route'] case final List<dynamic> routes) {
      for (final route in routes) {
        if (route is Map) {
          if (route[field] case final String value) {
            used.add(value);
          }
        }
      }
    }
  }
  final ordered = <String>[
    ...found,
    ...(used.where((item) => !found.contains(item)).toList()..sort()),
  ];
  return FieldChoices(ordered, open: true, labels: labels);
}

/// Opens the form for a new record of `kind`, or for the one keyed `recordKey`. Answers the
/// accepted change.
Future<RosterChange?> showRecordEditor(
  BuildContext context, {
  required MissionBoard board,
  required String kind,
  String? recordKey,
  String? station,
  String? initialKey,
}) {
  final narrow = MediaQuery.sizeOf(context).width < 600;
  return showDialog<RosterChange>(
    context: context,
    builder: (context) {
      final editor = _RecordEditor(
        board: board,
        kind: kind,
        recordKey: recordKey,
        station: station,
        initialKey: initialKey,
        narrow: narrow,
      );
      return narrow
          ? Dialog.fullscreen(child: editor)
          : Dialog(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 680),
                child: editor,
              ),
            );
    },
  );
}

class _RecordEditor extends StatefulWidget {
  const _RecordEditor({
    required this.board,
    required this.kind,
    required this.recordKey,
    required this.narrow,
    this.station,
    this.initialKey,
  });

  /// The key a new record starts with, which the person may still change.
  final String? initialKey;

  final MissionBoard board;
  final String kind;
  final String? recordKey;

  /// The Station whose own record this is; null for the global one.
  final String? station;
  final bool narrow;

  @override
  State<_RecordEditor> createState() => _RecordEditorState();
}

class _RecordEditorState extends State<_RecordEditor> {
  final _key = TextEditingController();
  RecordFormSpec? _spec;
  OoFormModel? _model;
  ChoicesFor? _choices;
  ProviderParts _parts = ProviderParts(providers: null);

  /// The record as stored: what the form does not draw is kept as it is.
  Map<String, Object?> _original = const {};

  /// The revision of the record read, sent with a save: `0` for a record that must be new.
  String _revision = '0';
  String? _failure;
  String? _problem;
  Map<String, String> _problems = const {};
  bool _saving = false;

  /// What the gateway held the change back for: the new values outside the policy in force, and
  /// saving again confirms it.
  RosterHeld? _held;

  /// The values a refusal judged; a refused change cannot be confirmed.
  List<SettingFinding> _refusedFindings = const [];
  bool _changed = false;

  /// The parent whose ceilings are kept, and what they are: what binds this Operation.
  String? _ceilingParent;
  List<OperationCeiling> _ceilings = const [];

  bool get _isNew => widget.recordKey == null;

  @override
  void initState() {
    super.initState();
    if (widget.initialKey case final key?) _key.text = key;
    unawaited(_load());
  }

  @override
  void dispose() {
    _key.dispose();
    _model?.removeListener(_changedModel);
    _model?.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final spec = await widget.board.loadRecordForm(widget.kind);
      var definition = const <String, Object?>{};
      var revision = '0';
      if (widget.recordKey case final key?) {
        final records = await widget.board.loadRoster(
          widget.kind,
          station: widget.station,
        );
        final record = records.records.where((record) => record.key == key);
        if (record.isEmpty) {
          throw StateError('$key is no longer in the roster.');
        }
        definition = record.single.definition;
        revision = record.single.revision;
      }
      final ProvidersReport providers;
      try {
        providers = await widget.board.loadProviders();
      } on Object {
        return _fail('The providers the hosts report could not be read.');
      }
      var discoveredModels = const <DiscoveredModels>[];
      if (widget.board.canReadRoster &&
          _formats(FieldSchema(spec.schema)).contains(_handlerFormat)) {
        try {
          discoveredModels = await widget.board.loadModels();
        } on StateError {
          discoveredModels = const [];
        }
      }
      final choices = await _choicesFor(
        widget.board,
        widget.kind,
        widget.recordKey,
        spec,
        providers,
        discoveredModels,
      );
      if (!mounted) return;
      final previous = _model;
      previous?.removeListener(_changedModel);
      final parts = ProviderParts(
        providers: providers,
        discovered: discoveredModels,
        stored: definition,
      );
      final shown =
          shaped(spec.schema, _deepCopy(definition)) as Map<String, Object?>? ??
          <String, Object?>{};
      setState(() {
        _spec = spec;
        _choices = choices;
        _parts = parts;
        _original = definition;
        _revision = revision;
        _model = ooFormModel(
          schema: settingsShown(spec.schema)! as Map<String, Object?>,
          form: spec.form,
          value: shown,
          partFor: parts.partFor,
        )..addListener(_changedModel);
        _changed = false;
        _problem = null;
        _problems = const {};
        _failure = null;
      });
      previous?.disposeAfterFrame();
      _changedModel();
    } on StateError catch (error) {
      if (mounted) setState(() => _failure = error.message);
    } on Object catch (error) {
      if (mounted) {
        setState(() => _failure = 'This form cannot be shown here: $error');
      }
    }
  }

  void _fail(String message) {
    if (mounted) setState(() => _failure = message);
  }

  static Object? _deepCopy(Object? value) => switch (value) {
    Map() => {
      for (final MapEntry(:key, :value) in value.entries)
        key as String: _deepCopy(value),
    },
    List() => [for (final item in value) _deepCopy(item)],
    _ => value,
  };

  /// Reads the ceilings of the Operations above `parent` when it changed.
  void _watchParent(Object? parent) {
    final name = parent is String ? parent.trim() : '';
    if (name == _ceilingParent) return;
    _ceilingParent = name;
    if (name.isEmpty) {
      if (_ceilings.isNotEmpty) setState(() => _ceilings = const []);
      return;
    }
    unawaited(() async {
      var found = const <OperationCeiling>[];
      try {
        found = (await widget.board.effectiveOperation(name)).locksBelow;
      } on Object {
        // Preview, a refusal or an answer this form cannot read: no ceilings are shown, and the
        // gateway still refuses a value past the ceiling on save.
        found = const [];
      }
      if (mounted && _ceilingParent == name) {
        setState(() => _ceilings = found);
      }
    }());
  }

  /// The choices of an enum field the ceilings rule out, by field and choice, with the reason.
  Map<String, Map<String, String>> _unavailableChoices() {
    final choices = <String, Map<String, String>>{};
    for (final ceiling in _ceilings) {
      if (ceiling.kind != 'one_of') continue;
      final all = _enumOf(_spec!.schema, ceiling.key);
      choices[ceiling.key] = {
        for (final choice in all)
          if (!ceiling.allowed.contains(choice))
            choice: 'Locked by ${ceiling.ancestor} at ${ceiling.shown}',
      };
    }
    return choices;
  }

  static List<String> _enumOf(Map<String, Object?> schema, String key) {
    Object? node = schema;
    for (final part in key.split('.')) {
      final properties = node is Map ? node['properties'] : null;
      node = properties is Map ? properties[part] : null;
    }
    if (node is! Map) return const [];
    for (final arm in [node, ...?(node['anyOf'] as List<dynamic>?)]) {
      if (arm is Map && arm['enum'] is List) {
        return (arm['enum'] as List).whereType<String>().toList();
      }
    }
    return const [];
  }

  void _changedModel() {
    final model = _model;
    if (model == null || !mounted) return;
    if (widget.kind == 'operations') _watchParent(model.read('parent'));
  }

  /// What the form holds, as the record: what it does not draw stays as stored.
  Map<String, Object?> _assemble(Map<String, String> issues) {
    final definition = _model!.value(issues: issues);
    _keepUndrawn(_original, definition, FieldSchema(_spec!.schema));
    return definition;
  }

  /// Copies what `stored` holds that `schema` does not declare into `into`.
  void _keepUndrawn(
    Map<Object?, Object?> stored,
    Map<String, Object?> into,
    FieldSchema schema,
  ) {
    final known = schema.memberKeys.toSet();
    if (known.isEmpty) return;
    // Where a provider's settings stand beside its name, what the form does not declare is theirs
    // (the part keeps it while that provider is chosen), not the record's.
    final beside = known.any(
      (key) =>
          schema.member(key)?.format?.startsWith(flatSettingsFormat) ?? false,
    );
    for (final MapEntry(:key, value: held) in stored.entries) {
      if (!known.contains(key)) {
        if (beside) continue;
        into.putIfAbsent(key as String, () => held);
      } else if (held is Map && into[key] is Map) {
        final inner = schema.member(key as String);
        if (inner != null) {
          _keepUndrawn(held, (into[key] as Map).cast<String, Object?>(), inner);
        }
      }
    }
  }

  /// Saves the form; [confirming] is the hold the person read and says yes to.
  Future<void> _save({RosterHeld? confirming}) async {
    final model = _model!;
    final spec = _spec!;
    final key = spec.fixedKey ?? widget.recordKey ?? _key.text.trim();
    if (key.isEmpty) {
      setState(() => _problem = '${spec.keyTitle}: this is needed.');
      return;
    }
    final issues = <String, String>{};
    final definition = _assemble(issues);
    // A settings form still being asked for is not saved over: nobody has seen it.
    for (final MapEntry(:key, value: text) in model.check().entries) {
      if (text == model.words.partPending) issues[key] = text;
    }
    if (widget.kind == 'operations') {
      final inherits = definition['inherit'] != false;
      for (final ceiling in _ceilings) {
        Object? value = definition;
        for (final part in ceiling.key.split('.')) {
          value = value is Map ? value[part] : null;
        }
        if (ceiling.refuses(value, inherits: inherits) case final reason?) {
          issues[ceiling.key] = reason;
        }
      }
    }
    if (issues.isNotEmpty) {
      setState(() {
        _problems = issues;
        _problem = 'Some fields need another look.';
      });
      return;
    }
    setState(() {
      _saving = true;
      _problem = null;
      _problems = const {};
      _changed = false;
      _held = null;
      _refusedFindings = const [];
    });
    try {
      final change = await widget.board.saveRosterRecord(
        widget.kind,
        key,
        definition,
        revision: _revision,
        confirm: confirming != null,
        approves: confirming?.approves,
        station: widget.station,
      );
      if (mounted) Navigator.of(context).pop(change);
    } on RosterHeld catch (held) {
      if (mounted) setState(() => _held = held);
    } on RosterRefused catch (refused) {
      if (!mounted) return;
      final field = model.fieldNamedIn(refused.reason);
      setState(() {
        _refusedFindings = refused.findings;
        if (field == null) {
          _problem = refused.reason;
        } else {
          _problems = {field: refused.reason};
          _problem = 'The roster refused this. See the field marked below.';
        }
      });
    } on RosterChanged {
      if (mounted) setState(() => _changed = true);
    } on Object catch (error) {
      if (mounted) {
        setState(
          () =>
              _problem = error is StateError ? error.message : error.toString(),
        );
      }
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  void _showConfiguration() {
    final model = _model;
    if (model == null) return;
    final key = _spec?.fixedKey ?? widget.recordKey ?? _key.text.trim();
    unawaited(
      showRecordConfiguration(
        context,
        kind: widget.kind,
        recordKey: key.isEmpty ? 'new' : key,
        definition: model.value(),
        schema: model.schema,
        secret: _isSecret,
        singleton: _spec?.fixedKey != null,
      ),
    );
  }

  String get _title {
    final name = _recordNames[widget.kind] ?? widget.kind;
    final where = widget.station == null ? '' : ' on ${widget.station}';
    if (_spec?.fixedKey != null) return '$name$where';
    return _isNew ? 'Add $name$where' : 'Edit ${widget.recordKey}$where';
  }

  /// The record as a save would store it, for the review of what changes; null while a field
  /// holds text that does not read.
  Map<String, Object?>? _pending() {
    if (_model == null) return null;
    final issues = <String, String>{};
    final definition = _assemble(issues);
    return issues.isEmpty ? definition : null;
  }

  /// Whether the setting the keys `steps` lead to is a secret by the form, a provider's settings
  /// included. Each step is written as the form writes it: a member of a group `a.b`, a position
  /// in a list `a[0]`, an entry of a map `a[b]`; the schema says which one a step is, and the
  /// form does where the schema does not (a provider's settings are parts of the form).
  bool _isSecret(List<String> steps) {
    final model = _model;
    if (model == null) return false;
    var path = '';
    FieldSchema? at = model.schema;
    for (final step in steps) {
      final String next;
      if (at?.member(step) != null) {
        next = memberPath(path, step);
      } else if (at?.items != null &&
          RegExp(r'^(0|[1-9]\d*)$').hasMatch(step)) {
        next = entryPath(path, int.parse(step));
      } else if (at?.values != null) {
        next = keyedPath(path, step);
      } else {
        final known = [
          memberPath(path, step),
          keyedPath(path, step),
        ].where((candidate) => model.field(candidate) != null);
        if (known.isEmpty) return false;
        next = known.first;
      }
      path = next;
      at = model.field(path);
    }
    return at?.sensitive ?? false;
  }

  List<RecordChange> _changes() {
    final pending = _pending();
    if (pending == null || _spec == null) return const [];
    return diffRecords(_original, pending, secret: _isSecret);
  }

  String _configurationText(RecordTextFormat format) {
    final key = _spec?.fixedKey ?? widget.recordKey ?? _key.text.trim();
    return recordConfigurationText(
      kind: widget.kind,
      recordKey: key.isEmpty ? 'new' : key,
      definition: _pending() ?? const {},
      schema: _model!.schema,
      secret: _isSecret,
      singleton: _spec?.fixedKey != null,
      format: format,
    );
  }

  @override
  Widget build(BuildContext context) {
    final spec = _spec;
    final model = _model;
    final theme = Theme.of(context);
    return Column(
      mainAxisSize: widget.narrow ? MainAxisSize.max : MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(24, 20, 24, 8),
          child: Semantics(
            header: true,
            child: Text(_title, style: theme.textTheme.titleLarge),
          ),
        ),
        Flexible(
          child: spec == null || model == null
              ? Padding(
                  padding: const EdgeInsets.all(24),
                  child: _failure != null
                      ? Text(_failure!)
                      : const Center(child: CircularProgressIndicator()),
                )
              : SingleChildScrollView(
                  padding: const EdgeInsets.fromLTRB(24, 0, 24, 12),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      if (_changed)
                        Padding(
                          padding: const EdgeInsets.only(bottom: 12),
                          child: _ChangedNotice(
                            onReload: () => unawaited(_load()),
                          ),
                        ),
                      if (_held case final held?)
                        Padding(
                          padding: const EdgeInsets.only(bottom: 12),
                          child: _HeldNotice(
                            held: held,
                            onConfirm: _saving
                                ? null
                                : () => unawaited(_save(confirming: held)),
                          ),
                        ),
                      if (_problem case final problem?)
                        Padding(
                          padding: const EdgeInsets.only(bottom: 12),
                          child: Text(
                            problem,
                            key: const Key('record-form-problem'),
                            style: TextStyle(color: theme.colorScheme.error),
                          ),
                        ),
                      if (_refusedFindings.isNotEmpty)
                        Padding(
                          padding: const EdgeInsets.only(bottom: 12),
                          child: SettingsFindings(
                            key: const Key('record-form-refused-findings'),
                            policy: _refusedFindings.first.policy,
                            findings: _refusedFindings,
                          ),
                        ),
                      if (widget.station != null)
                        Padding(
                          padding: const EdgeInsets.only(bottom: 12),
                          child: Text(
                            'This is the record Station ${widget.station} has of its own; '
                            'it wins over the global one on that Station only.',
                            key: const Key('record-form-scope'),
                            style: theme.textTheme.bodySmall,
                          ),
                        ),
                      if (widget.station != null)
                        Padding(
                          padding: const EdgeInsets.only(bottom: 12),
                          child: ConfigStatusBanner(
                            revision: _revision,
                            writable: true,
                            stations: widget.board.stationBoard.stations,
                            station: widget.station,
                          ),
                        ),
                      if (spec.fixedKey == null && _isNew)
                        Padding(
                          padding: const EdgeInsets.only(bottom: 16),
                          child: TextField(
                            key: const Key('record-form-key'),
                            controller: _key,
                            enabled: !_saving,
                            decoration: InputDecoration(
                              labelText: '${spec.keyTitle} (required)',
                              helperText: spec.keyDescription,
                              helperMaxLines: 3,
                              border: const OutlineInputBorder(),
                            ),
                          ),
                        ),
                      if (_ceilings.isNotEmpty)
                        Padding(
                          padding: const EdgeInsets.only(bottom: 12),
                          child: Column(
                            key: const Key('record-form-ceilings'),
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              for (final ceiling in _ceilings)
                                Text(
                                  ceiling.notice,
                                  style: theme.textTheme.bodySmall,
                                ),
                            ],
                          ),
                        ),
                      FormToolbar(key: ValueKey(model), model: model),
                      OoFormView(
                        // A reloaded record starts its boxes over.
                        key: ObjectKey(model),
                        model: model,
                        choicesFor: _choices,
                        fieldBuilder: _parts.builder,
                        problems: _problems,
                        enabled: !_saving,
                        unavailableChoices: _unavailableChoices(),
                      ),
                      ListenableBuilder(
                        listenable: model,
                        builder: (context, _) => ChangesPanel(
                          changes: _changes(),
                          configuration: _configurationText,
                          leftOut: recordLeftOut(
                            definition: _pending() ?? const {},
                            schema: model.schema,
                            secret: _isSecret,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 4, 16, 12),
          child: Wrap(
            alignment: WrapAlignment.end,
            spacing: 8,
            runSpacing: 4,
            children: [
              if (model != null)
                TextButton(
                  onPressed: _showConfiguration,
                  child: const Text('As configuration'),
                ),
              TextButton(
                onPressed: _saving ? null : () => Navigator.of(context).pop(),
                child: const Text('Cancel'),
              ),
              FilledButton(
                onPressed: _saving || model == null
                    ? null
                    : () => unawaited(_save()),
                child: Text(_saving ? 'Saving…' : 'Save'),
              ),
            ],
          ),
        ),
      ],
    );
  }
}

/// A change the gateway held back until the person has read it: what the save does, the values it
/// leaves outside the policy in force, and the button that saves it.
class _HeldNotice extends StatelessWidget {
  const _HeldNotice({required this.held, required this.onConfirm});

  final RosterHeld held;
  final VoidCallback? onConfirm;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return Card(
      key: const Key('record-form-held'),
      margin: EdgeInsets.zero,
      color: colors.errorContainer,
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 4,
          children: [
            Text(
              held.findings.isEmpty
                  ? 'Nothing was saved yet. Read what this save does besides your change:'
                  : 'Nothing was saved. This change leaves the record outside the policy in force:',
              style: TextStyle(color: colors.onErrorContainer),
            ),
            for (final line in held.changes)
              OoInline(
                '• $line',
                style: TextStyle(color: colors.onErrorContainer),
              ),
            if (held.findings.isNotEmpty)
              SettingsFindings(
                policy: held.findings.first.policy,
                findings: held.findings,
              ),
            Align(
              alignment: Alignment.centerRight,
              child: FilledButton(
                key: const Key('record-form-confirm'),
                onPressed: onConfirm,
                child: Text(
                  held.findings.isEmpty ? 'Save and approve' : 'Save anyway',
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _ChangedNotice extends StatelessWidget {
  const _ChangedNotice({required this.onReload});

  final VoidCallback onReload;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return Card(
      margin: EdgeInsets.zero,
      color: colors.errorContainer,
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              'Someone changed this record after you opened it, so nothing was '
              'saved. Reload shows what it holds now and drops what you typed here.',
              style: TextStyle(color: colors.onErrorContainer),
            ),
            Align(
              alignment: Alignment.centerRight,
              child: TextButton(
                onPressed: onReload,
                child: Text(
                  'Reload',
                  style: TextStyle(color: colors.onErrorContainer),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Add, edit and remove of one kind of record, for a page that shows those records: gated as
/// the Roster page is, on `roster.manage` and a roster that takes edits, and telling where the
/// Stations stand with what was saved.
mixin RecordActions<T extends StatefulWidget> on State<T> {
  MissionBoard get recordBoard;
  String get recordKind;

  /// Asked after an accepted change, to read the page's records again.
  Future<void> recordsChanged();

  bool _takesEdits = false;

  /// The roster revision the last accepted change moved to, until it is dismissed.
  String? savedRevision;

  bool get canChangeRecords =>
      recordBoard.canManageRecords(recordKind) && _takesEdits;

  Future<void> checkRecordsTakeEdits() async {
    if (!recordBoard.canManageRecords(recordKind)) return;
    try {
      final records = await recordBoard.loadRoster(recordKind);
      if (mounted) setState(() => _takesEdits = records.writable);
    } on StateError {
      if (mounted) setState(() => _takesEdits = false);
    }
  }

  void _saved(RosterChange change) {
    setState(() => savedRevision = change.revision);
    unawaited(recordsChanged());
  }

  Future<void> editRecord([String? key]) async {
    final change = await showRecordEditor(
      context,
      board: recordBoard,
      kind: recordKind,
      recordKey: key,
    );
    if (change != null && mounted) _saved(change);
  }

  Future<void> removeRecord(String key) async {
    final notices = OoNotice.of(context);
    void say(String text) => notices.show(text);
    try {
      final records = await recordBoard.loadRoster(recordKind);
      final found = records.records.where((record) => record.key == key);
      if (!mounted) return;
      final change = await confirmRemoveRecord(
        context,
        board: recordBoard,
        kind: recordKind,
        recordKey: key,
        revision: found.isEmpty ? null : found.single.revision,
      );
      if (change != null && mounted) _saved(change);
    } on RosterRefused catch (refused) {
      say('Refused: ${refused.reason}');
    } on RosterChanged {
      say('Someone changed this record meanwhile; nothing was removed.');
    } on StateError catch (error) {
      say(error.message);
    }
  }

  /// What the last change came to, when there is one to show.
  Widget? recordReachNote() {
    final revision = savedRevision;
    if (revision == null) return null;
    return RosterReachNote(
      revision: revision,
      stations: recordBoard.stationBoard.stations,
      onDismiss: () => setState(() => savedRevision = null),
    );
  }
}

/// The record as the configuration files would hold it, for reading and copying. A secret the
/// schema marks is not shown, nor one that `secret` knows by the keys down to it (a provider's
/// settings are not in the record's own schema).
Future<void> showRecordConfiguration(
  BuildContext context, {
  required String kind,
  required String recordKey,
  required Map<String, Object?> definition,
  required FieldSchema schema,
  bool Function(List<String> steps)? secret,
  bool singleton = false,
}) {
  String text(RecordTextFormat format) => recordConfigurationText(
    kind: kind,
    recordKey: recordKey,
    definition: definition,
    schema: schema,
    secret: secret,
    singleton: singleton,
    format: format,
  );
  return showDialog<void>(
    context: context,
    builder: (context) => AlertDialog(
      title: const Text('As configuration'),
      content: SizedBox(
        width: 560,
        child: SingleChildScrollView(
          child: RecordTextView(
            text: text,
            leftOut: recordLeftOut(
              definition: definition,
              schema: schema,
              secret: secret,
            ),
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Close'),
        ),
      ],
    ),
  );
}

/// Every place another record names the record `key` of `kind`, in words.
Future<List<String>> recordDependents(
  MissionBoard board,
  String kind,
  String key,
) async {
  final format = '$_recordFormat$kind';
  final found = <String>[];
  void walk(String owner, FieldSchema at, Object? value, String title) {
    final named = at.format == format || at.items?.format == format;
    if (named && (value == key || (value is List && value.contains(key)))) {
      found.add('$owner: $title');
    }
    if (value is Map) {
      for (final MapEntry(key: name, :value) in value.entries) {
        final member = at.member(name as String) ?? at.memberArm?.member(name);
        final inner = member ?? at.values;
        if (inner != null) {
          walk(owner, inner, value, member == null ? title : member.title);
        }
      }
    }
  }

  await Future.wait(
    _recordNames.entries.map((entry) async {
      final RecordFormSpec spec;
      final RosterRecords records;
      try {
        spec = await board.loadRecordForm(entry.key);
        records = await board.loadRoster(entry.key);
      } on Object {
        return;
      }
      for (final record in records.records) {
        if (entry.key == kind && record.key == key) continue;
        walk(
          '${entry.value} ${record.key}',
          FieldSchema(spec.schema),
          record.definition,
          entry.value,
        );
      }
    }),
  );
  return found..sort();
}

/// Asks before removing the record `key` of `kind`, naming what depends on it, and removes it.
/// Answers the accepted change; a failure is thrown as the gateway words it.
Future<RosterChange?> confirmRemoveRecord(
  BuildContext context, {
  required MissionBoard board,
  required String kind,
  required String recordKey,
  String? revision,
  String? station,
}) async {
  final dependents = await recordDependents(board, kind, recordKey);
  if (!context.mounted) return null;
  final confirmed = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      title: Text('Remove $recordKey?'),
      content: SizedBox(
        width: 480,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            spacing: 8,
            children: [
              const Text(
                'Every Station stops using it at its next poll. Running Runs keep '
                'the roster they started with.',
              ),
              if (dependents.isEmpty)
                const Text('Nothing else in the roster names it.')
              else ...[
                const Text(
                  'These name it, and the roster may refuse the removal:',
                ),
                for (final line in dependents) OoInline('• $line'),
              ],
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(false),
          child: const Text('Cancel'),
        ),
        FilledButton(
          onPressed: () => Navigator.of(context).pop(true),
          child: const Text('Remove'),
        ),
      ],
    ),
  );
  if (confirmed != true) return null;
  return board.deleteRosterRecord(
    kind,
    recordKey,
    revision: revision,
    station: station,
  );
}

/// Where the Stations stand with a roster revision: which run it, which do not yet, and what
/// any refused or waits to restart for.
class RosterReachNote extends StatelessWidget {
  const RosterReachNote({
    required this.revision,
    required this.stations,
    this.onDismiss,
    super.key,
  });

  /// In decimal.
  final String revision;
  final List<StationSummary> stations;
  final VoidCallback? onDismiss;

  @override
  Widget build(BuildContext context) {
    final small = Theme.of(context).textTheme.bodySmall;
    final reporting = [
      for (final station in stations)
        if (station.config case final config?) (station.stationId, config),
    ];
    final applied = [
      for (final (station, config) in reporting)
        if (config.revision == revision) station,
    ];
    final waiting = [
      for (final (station, config) in reporting)
        if (config.revision != revision) station,
    ];
    return Card(
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(12, 8, 4, 8),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                spacing: 2,
                children: [
                  Text(
                    'Saved as roster revision $revision. '
                    'Each Station takes it up at its next poll.',
                  ),
                  if (applied.isNotEmpty)
                    Text('Running it: ${applied.join(', ')}', style: small),
                  if (waiting.isNotEmpty)
                    Text('Not yet: ${waiting.join(', ')}', style: small),
                  for (final (station, config) in reporting) ...[
                    for (final reason in config.refused)
                      OoInline('$station refused: $reason', style: small),
                    for (final file in config.needsRestart)
                      Text(
                        '$station: $file changed; restart it to apply',
                        style: small,
                      ),
                  ],
                ],
              ),
            ),
            if (onDismiss != null)
              IconButton(
                tooltip: 'Dismiss',
                onPressed: onDismiss,
                icon: const Icon(Icons.close),
              ),
          ],
        ),
      ),
    );
  }
}

const _handlerFormat = '${providerFormat}ai6_agent_handler';

/// Every `format` a schema names, at any depth of groups, lists and maps.
Set<String> _formats(FieldSchema at, [int depth = 0]) {
  final found = <String>{};
  if (at.format ?? at.items?.format case final format?) found.add(format);
  if (depth > 12) return found;
  for (final key in at.memberKeys) {
    if (at.member(key) case final member?) {
      found.addAll(_formats(member, depth + 1));
    }
  }
  for (final inner in [at.values, at.memberArm, at.items]) {
    if (inner != null) found.addAll(_formats(inner, depth + 1));
  }
  return found;
}
