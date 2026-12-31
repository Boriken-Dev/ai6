import 'package:caney/shell.dart' show confirmRemoval;
import 'package:material_ui/material_ui.dart';

import '../shell/operation_names.dart';

/// Asks for one name; answers it trimmed, or null where the person gives up or leaves it.
Future<String?> askName(
  BuildContext context, {
  required String title,
  required String label,
  String initial = '',
  String action = 'Save',
}) async {
  final name = await showDialog<String>(
    context: context,
    builder: (context) => _NameDialog(
      title: title,
      label: label,
      initial: initial,
      action: action,
    ),
  );
  return name == null || name.isEmpty || name == initial ? null : name;
}

class _NameDialog extends StatefulWidget {
  const _NameDialog({
    required this.title,
    required this.label,
    required this.initial,
    required this.action,
  });

  final String title, label, initial, action;

  @override
  State<_NameDialog> createState() => _NameDialogState();
}

class _NameDialogState extends State<_NameDialog> {
  late final _name = TextEditingController(text: widget.initial);

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  void _done() => Navigator.of(context).pop(_name.text.trim());

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text(widget.title),
    content: TextField(
      key: const Key('account-name'),
      controller: _name,
      autofocus: true,
      decoration: InputDecoration(labelText: widget.label),
      onSubmitted: (_) => _done(),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.of(context).pop(),
        child: const Text('Cancel'),
      ),
      FilledButton(onPressed: _done, child: Text(widget.action)),
    ],
  );
}

/// The pool to move an account to, of [pools].
Future<String?> choosePool(BuildContext context, List<String> pools) =>
    showDialog<String>(
      context: context,
      builder: (context) => SimpleDialog(
        title: const Text('Move to pool'),
        children: [
          for (final pool in pools)
            SimpleDialogOption(
              onPressed: () => Navigator.of(context).pop(pool),
              child: Text(pool),
            ),
        ],
      ),
    );

/// What the person set for an account in the Edit dialog.
typedef AccountSettings = ({
  int? maxConcurrent,
  int priority,
  List<String> add,
  List<String> remove,
});

/// The Edit dialog of an account: [record] while the person may change its pool's record (runs at
/// once, priority), [stations] while they may change who holds its login. It signs the account in
/// again through [onSignIn], or says [whyNotAgain].
class AccountEditDialog extends StatefulWidget {
  const AccountEditDialog({
    required this.name,
    required this.record,
    required this.maxConcurrent,
    required this.priority,
    required this.onSignIn,
    this.whyNotAgain,
    this.stations,
    this.notes = const [],
    super.key,
  });

  final String name;
  final bool record;
  final int? maxConcurrent;
  final int priority;
  final List<String>? stations;

  /// Told that the dialog closed to sign the account in again.
  final VoidCallback onSignIn;
  final String? whyNotAgain;

  /// What the record and its provider say of it.
  final List<String> notes;

  @override
  State<AccountEditDialog> createState() => _AccountEditDialogState();
}

class _AccountEditDialogState extends State<AccountEditDialog> {
  late final _runs = TextEditingController(
    text: widget.maxConcurrent?.toString() ?? '',
  );
  late final _priority = TextEditingController(text: '${widget.priority}');
  final _station = TextEditingController();
  late final Set<String> _held = {...?widget.stations};

  @override
  void dispose() {
    _runs.dispose();
    _priority.dispose();
    _station.dispose();
    super.dispose();
  }

  /// The Stations to add and to remove, a name still in the field among them.
  AccountSettings get _settings {
    final typed = _station.text.trim();
    final held = {..._held, if (typed.isNotEmpty) typed};
    final before = {...?widget.stations};
    final runs = int.tryParse(_runs.text.trim());
    return (
      maxConcurrent: runs == null || runs < 1 ? null : runs,
      priority: int.tryParse(_priority.text.trim()) ?? widget.priority,
      add: held.difference(before).toList(),
      remove: before.difference(held).toList(),
    );
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text(widget.name),
    scrollable: true,
    content: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 12,
      children: [
        if (widget.whyNotAgain case final why?)
          Text(why)
        else
          OutlinedButton.icon(
            key: const Key('account-edit-sign-in'),
            onPressed: () {
              widget.onSignIn();
              Navigator.pop(context);
            },
            icon: const Icon(Icons.login),
            label: const Text('Sign in again'),
          ),
        if (widget.record) ...[
          TextField(
            key: const Key('account-edit-runs'),
            controller: _runs,
            keyboardType: TextInputType.number,
            decoration: const InputDecoration(
              labelText: 'Runs at once',
              helperText: 'Empty for no limit',
              border: OutlineInputBorder(),
            ),
          ),
          TextField(
            key: const Key('account-edit-priority'),
            controller: _priority,
            keyboardType: TextInputType.number,
            decoration: const InputDecoration(
              labelText: 'Priority',
              helperText: 'Higher goes first',
              border: OutlineInputBorder(),
            ),
          ),
        ],
        if (widget.stations != null) ...[
          Text(
            'Stations holding the login',
            style: Theme.of(context).textTheme.labelLarge,
          ),
          Wrap(
            spacing: 8,
            runSpacing: 4,
            children: [
              for (final station in _held)
                InputChip(
                  label: Text(station),
                  deleteButtonTooltipMessage: 'Remove Station $station',
                  onDeleted: () => setState(() => _held.remove(station)),
                ),
            ],
          ),
          TextField(
            key: const Key('account-edit-station'),
            controller: _station,
            decoration: const InputDecoration(
              labelText: 'Add a Station',
              border: OutlineInputBorder(),
            ),
          ),
        ],
        for (final note in widget.notes) Text(note),
      ],
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.of(context).pop(),
        child: const Text('Cancel'),
      ),
      FilledButton(
        onPressed: () => Navigator.of(context).pop(_settings),
        child: const Text('Save'),
      ),
    ],
  );
}

/// What a removal does with the login: null where the person keeps the account, else whether to
/// sign it out at the service first. [login] says a login is kept, [used] who uses it now.
Future<bool?> askRemoveAccount(
  BuildContext context, {
  required String name,
  required bool login,
  required List<String> used,
}) async {
  var signOut = false;
  final confirmed = await confirmRemoval(
    context,
    title: 'Remove $name?',
    action: 'Remove',
    content: StatefulBuilder(
      builder: (context, setState) => Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 8,
        children: [
          Text(
            used.isEmpty
                ? 'No Run uses it now.'
                : 'In use now by ${used.join(', ')}.',
          ),
          if (login) ...[
            Text(
              signOut
                  ? 'It is signed out at the service first. Remove it again once that is done.'
                  : 'It is only forgotten here: it stays signed in at the service.',
            ),
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              controlAffinity: ListTileControlAffinity.leading,
              value: signOut,
              onChanged: (value) => setState(() => signOut = value ?? false),
              title: const Text('Sign out at the service'),
            ),
          ],
        ],
      ),
    ),
  );
  return confirmed ? signOut : null;
}

/// Asks before a pool and its logins go.
Future<bool> askRemovePool(
  BuildContext context,
  String pool,
  int logins,
) => confirmRemoval(
  context,
  title: 'Remove pool $pool?',
  action: 'Remove',
  body: logins == 1
      ? 'Its login is forgotten here; it stays signed in at the service.'
      : 'Its $logins logins are forgotten here; they stay signed in at their services.',
);

/// A field of the pool record's schema, as the gateway describes it.
Map<String, Object?> _field(Map<String, Object?> schema, String name) =>
    switch (schema['properties']) {
      final Map<String, Object?> properties => switch (properties[name]) {
        final Map<String, Object?> field => field,
        _ => const {},
      },
      _ => const {},
    };

/// The choices of one value anywhere in [schema], with their words.
Map<String, String> _choices(Object? schema) {
  if (schema case {'type': 'string', 'enum': final List<Object?> values}) {
    final labels = schema['x-enum-labels'];
    return {
      for (final value in values.whereType<String>())
        value: switch (labels) {
          final Map<String, Object?> labels => '${labels[value] ?? value}',
          _ => value,
        },
    };
  }
  if (schema case {'anyOf': final List<Object?> any}) {
    for (final each in any) {
      final found = _choices(each);
      if (found.isNotEmpty) return found;
    }
  }
  return const {};
}

/// The Edit dialog of a pool: answers [definition] as the person left it.
class PoolEditDialog extends StatefulWidget {
  const PoolEditDialog({
    required this.name,
    required this.definition,
    required this.schema,
    required this.operations,
    super.key,
  });

  final String name;
  final Map<String, dynamic> definition;

  /// The schema of a pool record, whose titles and choices are used.
  final Map<String, Object?> schema;

  /// The Operations that may be chosen.
  final List<String> operations;

  @override
  State<PoolEditDialog> createState() => _PoolEditDialogState();
}

class _PoolEditDialogState extends State<PoolEditDialog> {
  late final Set<String> _chosen = {
    ...?(widget.definition['operations'] as List<dynamic>?)?.cast<String>(),
  };
  late bool _every = _chosen.isEmpty;
  late bool _outside = widget.definition['outside_operations'] == true;
  late bool _namedOnly = widget.definition['named_only'] == true;
  late Object? _strategy = widget.definition['strategy'];

  String _title(String name) =>
      '${_field(widget.schema, name)['title'] ?? name}';

  Map<String, dynamic> get _edited {
    final edited = {...widget.definition}
      ..remove('operations')
      ..remove('outside_operations')
      ..remove('named_only')
      ..remove('strategy');
    return {
      ...edited,
      if (!_every) 'operations': _chosen.toList()..sort(),
      if (!_every && _outside) 'outside_operations': true,
      if (_namedOnly) 'named_only': true,
      'strategy': ?_strategy,
    };
  }

  @override
  Widget build(BuildContext context) {
    final strategies = _choices(_field(widget.schema, 'strategy'));
    final several = _strategy is List<dynamic>;
    return AlertDialog(
      title: Text(widget.name),
      scrollable: true,
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 12,
        children: [
          Text(
            _title('operations'),
            style: Theme.of(context).textTheme.labelLarge,
          ),
          Wrap(
            spacing: 8,
            runSpacing: 6,
            children: [
              for (final (every, label) in const [
                (true, 'Every Operation'),
                (false, 'Chosen ones'),
              ])
                ChoiceChip(
                  label: Text(label),
                  selected: _every == every,
                  onSelected: (_) => setState(() => _every = every),
                ),
            ],
          ),
          if (!_every) ...[
            Wrap(
              spacing: 8,
              runSpacing: 6,
              children: [
                for (final operation in {...widget.operations, ..._chosen})
                  FilterChip(
                    label: Text(OperationNames.of(operation)),
                    selected: _chosen.contains(operation),
                    onSelected: (on) => setState(
                      () => on
                          ? _chosen.add(operation)
                          : _chosen.remove(operation),
                    ),
                  ),
              ],
            ),
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              controlAffinity: ListTileControlAffinity.leading,
              value: _outside,
              onChanged: (value) => setState(() => _outside = value ?? false),
              title: Text(_title('outside_operations')),
              subtitle: _outside
                  ? null
                  : const Text(
                      'M and the Stations\' charges cannot use this pool.',
                    ),
            ),
          ],
          if (several)
            Text(
              '${_title('strategy')}: ${(_strategy! as List<dynamic>).map((each) => strategies[each] ?? each).join(', then ')}',
            )
          else if (strategies.isNotEmpty)
            DropdownButtonFormField<String>(
              key: const Key('pool-strategy'),
              initialValue: strategies.containsKey(_strategy)
                  ? _strategy! as String
                  : strategies.keys.first,
              isExpanded: true,
              decoration: InputDecoration(
                labelText: _title('strategy'),
                border: const OutlineInputBorder(),
              ),
              items: [
                for (final MapEntry(:key, :value) in strategies.entries)
                  DropdownMenuItem(
                    value: key,
                    child: Text(value, overflow: TextOverflow.ellipsis),
                  ),
              ],
              onChanged: (value) => _strategy = value,
            ),
          CheckboxListTile(
            contentPadding: EdgeInsets.zero,
            controlAffinity: ListTileControlAffinity.leading,
            value: _namedOnly,
            onChanged: (value) => setState(() => _namedOnly = value ?? false),
            title: Text(_title('named_only')),
          ),
        ],
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Cancel'),
        ),
        FilledButton(
          onPressed: !_every && _chosen.isEmpty
              ? null
              : () => Navigator.of(context).pop(_edited),
          child: const Text('Save'),
        ),
      ],
    );
  }
}
