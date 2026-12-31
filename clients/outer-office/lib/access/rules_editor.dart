import 'package:caney_forms/caney_forms.dart' show CaneyForm;
import 'package:material_ui/material_ui.dart';

import '../forms/form_dialog.dart';
import '../forms/form_model.dart';
import '../main.dart';
import '../routes/oo_route.dart';
import '../widgets/oo_data_table.dart';
import '../widgets/oo_principals.dart';
import 'access_api.dart';

import 'package:caney/shell.dart' show ItemBrief;

/// The ordered rules of a policy, as a table. Order is meaning (the first rule that matches
/// decides), so the priority column is the rule's place in the list whatever the table is sorted
/// by, rows move by the move buttons, and Save sends the whole list with the revision it was
/// read at.
class RulesEditor extends StatefulWidget {
  const RulesEditor({
    required this.view,
    required this.operationId,
    required this.canEdit,
    required this.onSave,
    required this.board,
    required this.route,
    required this.onRoute,
    super.key,
  });

  final MissionBoard board;
  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;
  final AccessView view;
  final String? operationId;
  final bool canEdit;
  final ValueChanged<List<AccessRule>> onSave;

  @override
  State<RulesEditor> createState() => _RulesEditorState();
}

class _RulesEditorState extends State<RulesEditor> {
  late List<AccessRule> _rules = [...widget.view.rules];

  bool get _dirty {
    final saved = widget.view.rules;
    if (saved.length != _rules.length) return true;
    for (var i = 0; i < saved.length; i++) {
      if (saved[i].subject != _rules[i].subject ||
          saved[i].scope != _rules[i].scope ||
          saved[i].role != _rules[i].role ||
          saved[i].propagate != _rules[i].propagate) {
        return true;
      }
    }
    return false;
  }

  @override
  void didUpdateWidget(RulesEditor oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.view != widget.view) _rules = [...widget.view.rules];
  }

  void _move(int from, int to) {
    if (to < 0 || to >= _rules.length) return;
    setState(() => _rules.insert(to, _rules.removeAt(from)));
  }

  Future<void> _add() async {
    final principals = widget.board.principals;
    final roles = [for (final role in widget.view.roles) role.name];
    AccessRule? added;
    await showSpecFormDialog(
      context,
      title: 'Add rule',
      maxWidth: 580,
      form: AccessApi(widget.board, operationId: widget.operationId).ruleForm,
      value: {
        'scope': widget.operationId == null
            ? '*'
            : 'operation:${widget.operationId}',
        'role': roles.contains('operator') ? 'operator' : roles.firstOrNull,
      },
      builder: (context, model) => CaneyForm(
        model: model,
        saveLabel: 'Add',
        placeholder: OoFormModel.redacted,
        localPathPickers: false,
        choicesFor: (slot) =>
            slot.format == 'access:roles' ? FieldChoices(roles) : null,
        fieldBuilder: (context, slot, standard) => slot.path != 'subject'
            ? null
            : Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  standard,
                  OoPrincipalSuggestions(
                    listenable: model,
                    query: () => model.text('subject') ?? '',
                    principals: principals,
                    onSelect: (subject) => model.setText('subject', subject),
                  ),
                ],
              ),
        onSave: (_) {
          final role = model.text('role');
          if (!roles.contains(role)) return const {'role': 'This is needed.'};
          added = AccessRule(
            subject: model.text('subject')?.trim() ?? '',
            scope: model.text('scope')?.trim() ?? '',
            role: role!,
            propagate: model.read('propagate') != false,
          );
          return const {};
        },
      ),
    );
    if (added case final rule? when mounted) setState(() => _rules.add(rule));
  }

  @override
  Widget build(BuildContext context) {
    final edit = widget.canEdit;
    final principals = widget.board.principals;
    final indexed = [for (final (index, rule) in _rules.indexed) (index, rule)];
    return ListenableBuilder(
      listenable: principals,
      builder: (context, _) => _table(context, edit, principals, indexed),
    );
  }

  Widget _table(
    BuildContext context,
    bool edit,
    OoPrincipals principals,
    List<(int, AccessRule)> indexed,
  ) {
    String kind(AccessRule rule) => OoPrincipalRef.parse(rule.subject).kind;
    return Column(
      children: [
        Expanded(
          child: OoDataTable<(int, AccessRule)>(
            rows: indexed,
            rowId: (row) => '${row.$1}',
            noun: 'rules',
            route: widget.route,
            onRoute: widget.onRoute,
            defaultSort: ('priority', true),
            beside: [principals.revision],
            brief: (context, row) => ItemBrief(
              name:
                  '${row.$1 + 1}. ${ooPrincipalText(principals, row.$2.subject)}',
              rest: [
                row.$2.role,
                row.$2.scope,
                if (!row.$2.propagate) 'this scope only',
              ],
            ),
            searchText: (row) =>
                '${ooPrincipalText(principals, row.$2.subject)} ${row.$2.subject} '
                '${row.$2.scope} ${row.$2.role}',
            facets: [
              OoFacet(
                id: 'subject',
                label: 'Subject kind',
                values: (row) => [kind(row.$2)],
              ),
            ],
            columns: [
              OoColumn(
                id: 'priority',
                label: '#',
                width: 56,
                sortKey: (row) => row.$1,
                cell: (context, row) => Text('${row.$1 + 1}'),
              ),
              OoColumn(
                id: 'subject',
                label: 'Subject',
                flex: 3,
                sortKey: (row) =>
                    ooPrincipalText(principals, row.$2.subject).toLowerCase(),
                cell: (context, row) => OoPrincipalBadge(row.$2.subject),
              ),
              OoColumn(
                id: 'scope',
                label: 'Scope',
                flex: 2,
                sortKey: (row) => row.$2.scope,
                cell: (context, row) => Text(row.$2.scope),
              ),
              OoColumn(
                id: 'role',
                label: 'Role',
                flex: 2,
                sortKey: (row) => row.$2.role,
                cell: (context, row) => Text(
                  '${row.$2.role}${row.$2.propagate ? '' : ' (this scope only)'}'
                  '${row.$2.editor == null ? '' : ' - ${row.$2.editor}'}',
                ),
              ),
              if (edit)
                OoColumn(
                  id: 'actions',
                  label: 'Actions',
                  actions: true,
                  width: 150,
                  cell: (context, row) => Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      IconButton(
                        tooltip: 'Move rule ${row.$1 + 1} up',
                        icon: const Icon(Icons.arrow_upward),
                        onPressed: row.$1 == 0
                            ? null
                            : () => _move(row.$1, row.$1 - 1),
                      ),
                      IconButton(
                        tooltip: 'Move rule ${row.$1 + 1} down',
                        icon: const Icon(Icons.arrow_downward),
                        onPressed: row.$1 == _rules.length - 1
                            ? null
                            : () => _move(row.$1, row.$1 + 1),
                      ),
                      IconButton(
                        tooltip: 'Delete rule ${row.$1 + 1}',
                        icon: const Icon(Icons.delete_outline),
                        onPressed: () =>
                            setState(() => _rules.removeAt(row.$1)),
                      ),
                    ],
                  ),
                ),
            ],
          ),
        ),
        if (edit)
          Padding(
            padding: const EdgeInsets.all(16),
            child: Row(
              children: [
                OutlinedButton.icon(
                  icon: const Icon(Icons.add),
                  label: const Text('Add rule'),
                  onPressed: _add,
                ),
                const SizedBox(width: 12),
                FilledButton(
                  onPressed: _dirty ? () => widget.onSave([..._rules]) : null,
                  child: const Text('Save'),
                ),
              ],
            ),
          ),
        if (widget.view.orphaned.isNotEmpty)
          Padding(
            padding: const EdgeInsets.fromLTRB(24, 0, 24, 16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                for (final (item, reason) in widget.view.orphaned)
                  Text('Not applied - $item: $reason'),
              ],
            ),
          ),
      ],
    );
  }
}
