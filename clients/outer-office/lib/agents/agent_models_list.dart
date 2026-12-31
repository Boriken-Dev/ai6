/// An Agent's models as cards in order, the dialog that changes one, and how a Run picks.
library;

import 'package:caney/shell.dart' show ShellDialog, showShellDialog;
import 'package:material_ui/material_ui.dart';

import '../pools/models_section.dart';
import '../roster/reported_providers.dart';
import '../theme/oo_tokens.dart';
import 'agent_models.dart';

/// One entry of the list: the service, model and effort, the pool it names, whether it can run
/// now, then [children] and [actions].
class AgentEntryCard extends StatelessWidget {
  const AgentEntryCard({
    required this.number,
    required this.service,
    this.model,
    this.effort,
    this.pool,
    this.standing,
    this.children = const [],
    this.actions = const [],
    super.key,
  });

  final int number;
  final String service;
  final String? model;
  final String? effort;
  final String? pool;
  final EntryStanding? standing;
  final List<Widget> children;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final theme = Theme.of(context);
    return Card(
      margin: const EdgeInsets.only(bottom: 8),
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 4,
          children: [
            Text(
              [
                '$number. $service',
                model ?? 'its default model',
                if (effort != null) 'effort $effort',
              ].join(' · '),
              style: theme.textTheme.titleSmall,
            ),
            if (pool != null)
              Text('Pool $pool', style: TextStyle(color: tokens.muted)),
            if (standing case final standing?)
              Row(
                children: [
                  Icon(
                    standing.ready
                        ? Icons.check_circle_outline
                        : Icons.hourglass_bottom,
                    size: 18,
                    color: standing.ready ? tokens.success : tokens.warning,
                  ),
                  const SizedBox(width: 6),
                  Flexible(child: Text(standing.words)),
                ],
              ),
            ...children,
            if (actions.isNotEmpty)
              Align(
                alignment: AlignmentDirectional.centerEnd,
                child: Wrap(children: actions),
              ),
          ],
        ),
      ),
    );
  }
}

/// The list a person changes: add, edit, remove and reorder, and the choice under it.
class AgentModelsEditor extends StatelessWidget {
  const AgentModelsEditor({
    required this.draft,
    required this.room,
    required this.onEdit,
    this.basedOn,
    super.key,
  });

  final AgentModelsDraft draft;
  final AgentRoom room;

  /// Opens the dialog of the entry at this place, or of a new one for null.
  final void Function(int? at) onEdit;

  /// The Agent this one starts from, whose models it has while it names none.
  final String? basedOn;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: draft,
    builder: (context, _) {
      final entries = draft.value.entries;
      final muted = TextStyle(color: OoTokens.of(context).muted);
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 8),
        child: Column(
          key: const Key('agent-models'),
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.only(bottom: 8),
              child: Text(
                'Models',
                style: Theme.of(context).textTheme.titleMedium,
              ),
            ),
            if (entries.isEmpty)
              Padding(
                padding: const EdgeInsets.only(bottom: 8),
                child: Text(
                  basedOn == null
                      ? 'No model yet. Its Runs need one.'
                      : 'It runs on the models of $basedOn.',
                  style: muted,
                ),
              ),
            for (final (at, entry) in entries.indexed)
              AgentEntryCard(
                key: ValueKey('model-$at'),
                number: at + 1,
                service: entry.handler == null && basedOn != null
                    ? 'The service of $basedOn'
                    : room.service(entry.handler),
                model: entry.model,
                effort: entry.effort,
                pool: entry.pool,
                standing: room.standing(entry.handler, entry.model, entry.pool),
                actions: [
                  IconButton(
                    key: ValueKey('model-up-$at'),
                    tooltip: 'Move model ${at + 1} up',
                    onPressed: at == 0 ? null : () => draft.move(at, -1),
                    icon: const Icon(Icons.arrow_upward),
                  ),
                  IconButton(
                    key: ValueKey('model-down-$at'),
                    tooltip: 'Move model ${at + 1} down',
                    onPressed: at == entries.length - 1
                        ? null
                        : () => draft.move(at, 1),
                    icon: const Icon(Icons.arrow_downward),
                  ),
                  IconButton(
                    key: ValueKey('model-edit-$at'),
                    tooltip: 'Change model ${at + 1}',
                    onPressed: () => onEdit(at),
                    icon: const Icon(Icons.edit_outlined),
                  ),
                  IconButton(
                    key: ValueKey('model-remove-$at'),
                    tooltip: 'Remove model ${at + 1}',
                    onPressed: () => draft.remove(at),
                    icon: const Icon(Icons.delete_outline),
                  ),
                ],
              ),
            Align(
              alignment: AlignmentDirectional.centerStart,
              child: OutlinedButton.icon(
                key: const Key('model-add'),
                onPressed: () => onEdit(null),
                icon: const Icon(Icons.add, size: 18),
                label: const Text('Add a model'),
              ),
            ),
            if (entries.length > 1) _BalanceChoice(draft: draft),
          ],
        ),
      );
    },
  );
}

/// How a Run picks among several models.
class _BalanceChoice extends StatelessWidget {
  const _BalanceChoice({required this.draft});

  final AgentModelsDraft draft;

  static String? _word(Object? balance) => switch (balance) {
    null || 'headroom' || ['headroom'] => 'headroom',
    'priority' || ['priority'] => 'priority',
    _ => null,
  };

  @override
  Widget build(BuildContext context) {
    final stored = draft.stored;
    final other = _word(stored) == null ? stored : null;
    final chosen = _word(draft.value.balance) ?? 'stored';
    final ranked = draft.value.entries.any(
      (entry) => (entry.members['priority'] ?? 0) != 0,
    );
    Widget choice(String value, String words) => RadioListTile<String>(
      key: Key('balance-$value'),
      contentPadding: EdgeInsets.zero,
      value: value,
      title: Text(words),
    );
    return Padding(
      padding: const EdgeInsets.only(top: 16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            'Which one a Run takes',
            style: Theme.of(context).textTheme.titleSmall,
          ),
          RadioGroup<String>(
            groupValue: chosen,
            onChanged: (value) =>
                draft.pick(value == 'stored' ? stored : value),
            child: Column(
              children: [
                choice('headroom', 'The one with the most usage left'),
                choice(
                  'priority',
                  'The first in this list that has usage left',
                ),
                if (other != null)
                  choice(
                    'stored',
                    'As stored: ${other is List ? other.join(', then ') : other}',
                  ),
              ],
            ),
          ),
          if (chosen == 'priority' && ranked)
            Text(
              'Some models set a priority of their own, under More settings: '
              'the highest goes before the order here.',
              style: TextStyle(color: OoTokens.of(context).muted),
            ),
        ],
      ),
    );
  }
}

/// Asks for one entry's service, model and effort. [more] opens the rest of what it holds.
/// Answers null when the person cancels.
Future<AgentEntry?> showAgentEntryDialog(
  BuildContext context, {
  required String title,
  required AgentEntry? entry,
  required AgentRoom room,
  required ProvidersReport providers,
  required List<DiscoveredModels> discovered,
  required Future<Map<String, Object?>?> Function(Map<String, Object?> members)
  more,
  required bool needsService,
}) => showShellDialog<AgentEntry>(
  context,
  selectableText: false,
  builder: (context) => _EntryDialog(
    title: title,
    entry: entry,
    room: room,
    providers: providers,
    discovered: discovered,
    more: more,
    needsService: needsService || entry == null,
  ),
);

class _EntryDialog extends StatefulWidget {
  const _EntryDialog({
    required this.title,
    required this.entry,
    required this.room,
    required this.providers,
    required this.discovered,
    required this.more,
    required this.needsService,
  });

  final String title;
  final AgentEntry? entry;
  final AgentRoom room;
  final ProvidersReport providers;
  final List<DiscoveredModels> discovered;
  final Future<Map<String, Object?>?> Function(Map<String, Object?> members)
  more;
  final bool needsService;

  @override
  State<_EntryDialog> createState() => _EntryDialogState();
}

class _EntryDialogState extends State<_EntryDialog> {
  late Map<String, Object?> _members = {...?widget.entry?.members};
  late final _model = TextEditingController(text: widget.entry?.model ?? '');
  late String? _handler = widget.entry?.handler;
  late String _effort = widget.entry?.effort ?? '';

  /// What a change of service left out.
  String? _left;

  @override
  void initState() {
    super.initState();
    _model.addListener(() => setState(() {}));
  }

  @override
  void dispose() {
    _model.dispose();
    super.dispose();
  }

  Iterable<DiscoveredModels> get _found =>
      widget.discovered.where((found) => found.handler == _handler);

  /// The services hosts report and Stations have installed; with no report, none, so the
  /// person types one.
  Set<String> get _known {
    final reported = {
      for (final provider in widget.providers.serving('ai6_agent_handler'))
        provider.id,
    };
    return reported.isEmpty
        ? reported
        : {...reported, ...?widget.room.installed};
  }

  Map<String, String?> get _models => {
    for (final found in _found)
      for (final model
          in found.options.models.value ?? const <DiscoveredModel>[])
        model.id: model.name,
  };

  /// The efforts the model named takes, else the service's.
  List<String> _efforts(String model) {
    final own = {
      for (final found in _found)
        for (final each
            in found.options.models.value ?? const <DiscoveredModel>[])
          if (each.id == model) ...each.efforts,
    };
    if (own.isNotEmpty) return own.toList();
    return {
      for (final found in _found)
        for (final effort
            in found.options.efforts.value ?? const <DiscoveredChoice>[])
          effort.id,
    }.toList();
  }

  void _choose(String? handler) {
    if (handler == _handler) return;
    final dropped = [
      if (_members.remove('pool') != null) 'pool',
      if (_members.remove('handler_settings') != null) 'handler settings',
    ];
    setState(() {
      _left = dropped.isEmpty || _handler == null
          ? null
          : 'Its ${dropped.join(' and ')} were for '
                '${widget.room.service(_handler)} and are left out.';
      _handler = handler;
      _effort = '';
      _model.clear();
    });
  }

  /// A model picked from the list keeps an effort only if it takes it.
  void _picked(String? model) {
    if (model == null) return;
    final efforts = _efforts(model);
    if (efforts.isNotEmpty && !efforts.contains(_effort)) {
      setState(() => _effort = '');
    }
  }

  Map<String, Object?> get _now {
    final model = _model.text.trim();
    return {
      for (final MapEntry(:key, :value) in _members.entries)
        if (key != 'model' && key != 'effort') key: value,
      'handler': ?_handler,
      if (model.isNotEmpty) 'model': model,
      if (_effort.isNotEmpty) 'effort': _effort,
    };
  }

  Future<void> _more() async {
    final changed = await widget.more(_now);
    if (changed == null || !mounted) return;
    final entry = AgentEntry(changed);
    setState(() {
      _members = {...changed};
      _handler = entry.handler;
      _effort = entry.effort ?? '';
      _model.text = entry.model ?? '';
    });
  }

  @override
  Widget build(BuildContext context) {
    final model = _model.text.trim();
    final efforts = _efforts(model);
    final models = _models;
    final known = _known;
    return ShellDialog(
      title: widget.title,
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 16,
        children: [
          const SizedBox.shrink(),
          if (known.isEmpty)
            TextFormField(
              key: const Key('entry-service-typed'),
              initialValue: _handler,
              decoration: const InputDecoration(
                labelText: 'Service',
                helperText: 'No host has reported its services: type its ID.',
                border: OutlineInputBorder(),
              ),
              onChanged: (value) => setState(
                () => _handler = value.trim().isEmpty ? null : value.trim(),
              ),
            )
          else
            DropdownButtonFormField<String>(
              key: ValueKey('entry-service-$_handler'),
              initialValue: _handler,
              isExpanded: true,
              decoration: const InputDecoration(
                labelText: 'Service',
                border: OutlineInputBorder(),
              ),
              items: [
                for (final id in {...known, ?_handler})
                  DropdownMenuItem(
                    value: id,
                    child: Text(
                      widget.room.service(id),
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
              ],
              onChanged: _choose,
            ),
          if (_left case final left?) Text(left),
          DropdownMenu<String>(
            key: const Key('entry-model'),
            controller: _model,
            expandedInsets: EdgeInsets.zero,
            requestFocusOnTap: true,
            enableSearch: false,
            label: const Text('Model'),
            helperText: models.isEmpty
                ? 'No account has listed its models: type the name. Empty takes '
                      'the service\'s default.'
                : 'Pick one or type a name. Empty takes the service\'s default.',
            dropdownMenuEntries: [
              for (final MapEntry(key: id, value: name) in models.entries)
                DropdownMenuEntry(
                  value: id,
                  label: id,
                  trailingIcon: name == null || name == id ? null : Text(name),
                ),
            ],
            onSelected: _picked,
          ),
          if (efforts.isEmpty)
            TextFormField(
              key: ValueKey('entry-effort-typed-$_handler'),
              initialValue: _effort,
              decoration: const InputDecoration(
                labelText: 'Effort',
                helperText: 'Empty takes the model\'s default.',
                border: OutlineInputBorder(),
              ),
              onChanged: (value) => _effort = value.trim(),
            )
          else
            DropdownButtonFormField<String>(
              key: ValueKey('entry-effort-${efforts.join(',')}-$_effort'),
              initialValue: _effort,
              isExpanded: true,
              decoration: const InputDecoration(
                labelText: 'Effort',
                border: OutlineInputBorder(),
              ),
              items: [
                const DropdownMenuItem(
                  value: '',
                  child: Text("The model's default"),
                ),
                for (final effort in {
                  ...efforts,
                  if (_effort.isNotEmpty) _effort,
                })
                  DropdownMenuItem(value: effort, child: Text(effort)),
              ],
              onChanged: (value) => setState(() => _effort = value ?? ''),
            ),
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: TextButton.icon(
              key: const Key('entry-more'),
              onPressed: _handler == null ? null : _more,
              icon: const Icon(Icons.tune, size: 18),
              label: const Text('More settings'),
            ),
          ),
        ],
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Cancel'),
        ),
        FilledButton(
          key: const Key('entry-done'),
          onPressed: widget.needsService && _handler == null
              ? null
              : () =>
                    Navigator.of(context)
                        .pop(widget.entry?.holding(_now) ?? AgentEntry(_now)),
          child: Text(widget.entry == null ? 'Add' : 'Done'),
        ),
      ],
    );
  }
}
