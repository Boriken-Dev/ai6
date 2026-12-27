// The Mission proposals page and the Agent roles pages.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

class MissionProposalsPage extends StatefulWidget {
  const MissionProposalsPage({
    required this.board,
    required this.route,
    required this.onRoute,
    super.key,
  });

  final MissionBoard board;

  /// A Briefings route: its `operation_id` and `item_id` (a proposal ID).
  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;

  @override
  State<MissionProposalsPage> createState() => _MissionProposalsPageState();
}

class _MissionProposalsPageState extends State<MissionProposalsPage> {
  Future<List<MissionProposalSummary>>? _proposals;
  bool _deciding = false;

  List<String> get _operations => widget.board.proposalOperations;

  /// The route's Operation, else the first this person may create Missions in.
  String? get _operationId =>
      widget.route['operation_id'] ??
      (_operations.isEmpty ? null : _operations.first);

  void _load() {
    final operationId = _operationId;
    _proposals = operationId != null && _operations.contains(operationId)
        ? widget.board.loadMissionProposals(operationId)
        : null;
  }

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(MissionProposalsPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.route['operation_id'] != widget.route['operation_id']) {
      _load();
    }
  }

  void _selectOperation(String? operationId) {
    if (operationId == null) return;
    widget.onRoute(
      widget.route.without('item_id').withField('operation_id', operationId),
    );
  }

  Future<void> _decide(
    MissionProposalSummary proposal, {
    required bool approve,
  }) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(approve ? 'Approve Mission proposal?' : 'Reject proposal?'),
        content: Text(
          approve
              ? 'Queue “${revealInvisible(proposal.title)}” as a Mission in ${OperationNames.of(proposal.operationId)}? M will assign it under the Operation policy.'
              : 'Reject “${revealInvisible(proposal.title)}” and keep it out of runnable intake?',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(true),
            child: Text(approve ? 'Approve and queue' : 'Reject'),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;
    setState(() => _deciding = true);
    try {
      await widget.board.decideMissionProposal(
        operationId: proposal.operationId,
        proposalId: proposal.id,
        approve: approve,
      );
      if (!mounted) return;
      setState(() {
        _proposals = widget.board.loadMissionProposals(proposal.operationId);
      });
      OoNotice.of(
        context,
      ).show(approve ? 'Proposal queued as a Mission.' : 'Proposal rejected.');
    } on Object catch (error) {
      if (mounted) {
        OoNotice.of(context).error(error.toString());
      }
    } finally {
      if (mounted) setState(() => _deciding = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final operations = _operations;
    final operationId = _operationId;
    final itemId = widget.route['item_id'];
    if (operations.isNotEmpty &&
        operationId != null &&
        !operations.contains(operationId)) {
      return Center(
        child: Text(
          'Operation ${OperationNames.of(operationId)} does not grant this account Mission creation.',
        ),
      );
    }
    return Padding(
      padding: const EdgeInsets.all(24),
      child: operations.isEmpty
          ? const Center(
              child: Text('No Operations grant Mission creation access.'),
            )
          : Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 420),
                  child: DropdownButtonFormField<String>(
                    // Keyed so that a route change replaces the field's first value.
                    key: ValueKey(operationId),
                    initialValue: operationId,
                    decoration: const InputDecoration(labelText: 'Operation'),
                    items: operations
                        .map(
                          (id) => DropdownMenuItem(value: id, child: Text(id)),
                        )
                        .toList(growable: false),
                    onChanged: _selectOperation,
                  ),
                ),
                const SizedBox(height: 8),
                OoFilterBar(
                  route: widget.route,
                  onRoute: widget.onRoute,
                  padding: EdgeInsets.zero,
                ),
                const SizedBox(height: 8),
                Row(
                  children: [
                    Expanded(
                      child: Text(
                        'An Agent asks to start this work; none of it runs until you approve it.',
                        style: Theme.of(context).textTheme.titleMedium,
                      ),
                    ),
                    IconButton(
                      tooltip: 'Refresh proposals',
                      onPressed: operationId == null || _deciding
                          ? null
                          : () => setState(() {
                              _proposals = widget.board.loadMissionProposals(
                                operationId,
                              );
                            }),
                      icon: const Icon(Icons.refresh),
                    ),
                  ],
                ),
                if (widget.board.demo)
                  const Align(
                    alignment: Alignment.centerLeft,
                    child: Chip(label: Text('Demo data: decisions are off')),
                  ),
                const SizedBox(height: 8),
                if (operationId != null)
                  ConstrainedBox(
                    // The Mission proposals below keep the page's room to scroll.
                    constraints: BoxConstraints(
                      maxHeight: MediaQuery.sizeOf(context).height / 2,
                    ),
                    child: SingleChildScrollView(
                      child: IssueProposalsPanel(
                        board: widget.board,
                        operationId: operationId,
                        itemId: itemId,
                      ),
                    ),
                  ),
                Expanded(
                  child: FutureBuilder<List<MissionProposalSummary>>(
                    future: _proposals,
                    builder: (context, snapshot) {
                      if (snapshot.hasError) {
                        return Center(child: Text(snapshot.error.toString()));
                      }
                      if (!snapshot.hasData) {
                        return const Center(child: CircularProgressIndicator());
                      }
                      final proposals = [
                        for (final proposal in snapshot.data!)
                          if (itemId == null || proposal.id == itemId) proposal,
                      ];
                      if (proposals.isEmpty) {
                        return Center(
                          child: Text(
                            itemId == null
                                ? 'No pending Mission proposals. An Agent proposes a Mission '
                                      'here, and it runs only once you approve it.'
                                : 'No pending Mission proposal $itemId in Operation '
                                      '${OperationNames.of('$operationId')}.',
                          ),
                        );
                      }
                      return ListView.separated(
                        itemCount: proposals.length,
                        separatorBuilder: (context, index) =>
                            const SizedBox(height: 12),
                        itemBuilder: (context, index) {
                          final proposal = proposals[index];
                          return Card(
                            child: Padding(
                              padding: const EdgeInsets.all(16),
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Text(
                                    revealInvisible(proposal.title),
                                    style: Theme.of(context)
                                        .textTheme
                                        .titleMedium,
                                  ),
                                  const SizedBox(height: 8),
                                  SelectableText(
                                    revealInvisible(proposal.body),
                                  ),
                                  const SizedBox(height: 12),
                                  OoLinkLine([
                                    (
                                      'Proposed by ${proposal.proposerAgentId}',
                                      OoLinkTo.agent(
                                        proposal.proposerAgentId,
                                        operation: proposal.operationId,
                                      ),
                                    ),
                                    (
                                      'Parent Mission ${proposal.parentMissionId}',
                                      OoLinkTo.mission(
                                        proposal.operationId,
                                        proposal.parentMissionId,
                                      ),
                                    ),
                                    (
                                      'Run ${proposal.proposerRunId}',
                                      OoLinkTo.run(
                                        proposal.operationId,
                                        proposal.proposerRunId,
                                      ),
                                    ),
                                  ], style: DefaultTextStyle.of(context).style),
                                  if (proposal.role != null ||
                                      proposal.tags.isNotEmpty)
                                    Padding(
                                      padding: const EdgeInsets.only(top: 6),
                                      child: Text(
                                        [
                                          if (proposal.role != null)
                                            'Role: ${revealInvisible(proposal.role!)}',
                                          if (proposal.tags.isNotEmpty)
                                            'Tags: ${revealInvisible(proposal.tags.join(', '))}',
                                        ].join(' · '),
                                      ),
                                    ),
                                  const SizedBox(height: 6),
                                  ...switch (proposal.vetting) {
                                    null => [
                                      const Text('Vetting: not finished'),
                                    ],
                                    [] => [
                                      const Text('Vetting: nothing found'),
                                    ],
                                    final findings => [
                                      const Text('Vetting found:'),
                                      for (final finding in findings)
                                        OoInline('• ${finding.line}'),
                                    ],
                                  },
                                  const SizedBox(height: 12),
                                  Wrap(
                                    spacing: 8,
                                    children: [
                                      OutlinedButton.icon(
                                        onPressed:
                                            _deciding || widget.board.demo
                                            ? null
                                            : () => _decide(
                                                proposal,
                                                approve: false,
                                              ),
                                        icon: const Icon(Icons.close),
                                        label: const Text('Reject'),
                                      ),
                                      FilledButton.icon(
                                        onPressed:
                                            _deciding || widget.board.demo
                                            ? null
                                            : () => _decide(
                                                proposal,
                                                approve: true,
                                              ),
                                        icon: const Icon(
                                          Icons.playlist_add_check,
                                        ),
                                        label: const Text('Approve and queue'),
                                      ),
                                    ],
                                  ),
                                ],
                              ),
                            ),
                          );
                        },
                      );
                    },
                  ),
                ),
              ],
            ),
    );
  }
}

class AgentRolesPage extends StatefulWidget {
  const AgentRolesPage({
    required this.board,
    required this.route,
    required this.onRoute,
    super.key,
  });

  final MissionBoard board;

  /// An Agents route: its `operation_id` and `role`.
  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;

  @override
  State<AgentRolesPage> createState() => _AgentRolesPageState();
}

class _AgentRolesPageState extends State<AgentRolesPage> {
  Future<List<AgentRoleSummary>>? _roles;

  List<String> get _operations =>
      widget.board.userSession?.operations
          .where(
            (operation) =>
                widget.board.canReadAgentRoles(operation.operationId),
          )
          .map((operation) => operation.operationId)
          .toList(growable: false) ??
      const [];

  /// The route's Operation, else the first whose roles this person may read.
  String? get _operationId =>
      widget.route['operation_id'] ??
      (_operations.isEmpty ? null : _operations.first);

  void _load() {
    final operationId = _operationId;
    _roles = operationId != null && _operations.contains(operationId)
        ? widget.board.loadAgentRoles(operationId)
        : null;
  }

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(AgentRolesPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.route['operation_id'] != widget.route['operation_id']) {
      _load();
    }
  }

  void _selectOperation(String? operationId) {
    if (operationId == null) return;
    widget.onRoute(
      widget.route.without('role').withField('operation_id', operationId),
    );
  }

  Future<void> _editRole([AgentRoleSummary? role]) async {
    final operationId = _operationId;
    if (operationId == null ||
        !widget.board.canConfigureAgentRoles(operationId)) {
      return;
    }
    final edited = await showOoFormEditor<AgentRoleSummary>(
      context: context,
      form: () => widget.board.loadRecordForm(
        'agent_roles',
        path:
            '/v1/user/operations/${Uri.encodeComponent(operationId)}/agent-role-form',
      ),
      title: role == null ? 'Add Agent role' : 'Edit ${role.id}',
      editor: (spec) => AgentRoleEditorDialog(initial: role, spec: spec),
    );
    if (edited == null || !mounted) return;
    try {
      await widget.board.saveAgentRole(operationId, edited);
      setState(() => _roles = widget.board.loadAgentRoles(operationId));
      if (mounted) {
        OoNotice.of(context).show('Agent role saved.');
      }
    } on Object catch (error) {
      if (mounted) {
        OoNotice.of(context).error(error.toString());
      }
    }
  }

  Future<void> _removeRole(String roleId) async {
    final operationId = _operationId;
    if (operationId == null ||
        !widget.board.canConfigureAgentRoles(operationId)) {
      return;
    }
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text('Remove $roleId override?'),
        content: const Text(
          'Missions in this Operation will use the Station role definition again.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(true),
            child: const Text('Remove override'),
          ),
        ],
      ),
    );
    if (confirmed != true) return;
    try {
      await widget.board.deleteAgentRole(operationId, roleId);
      setState(() => _roles = widget.board.loadAgentRoles(operationId));
    } on Object catch (error) {
      if (mounted) {
        OoNotice.of(context).error(error.toString());
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final operations = _operations;
    final operationId = _operationId;
    final canConfigure =
        operationId != null &&
        widget.board.canConfigureAgentRoles(operationId) &&
        !widget.board.demo;
    final roleId = widget.route['role'];
    if (operations.isNotEmpty &&
        operationId != null &&
        !operations.contains(operationId)) {
      return Center(
        child: Text(
          'Operation ${OperationNames.of(operationId)} does not grant this account Agent role access.',
        ),
      );
    }
    return Padding(
      padding: const EdgeInsets.all(24),
      child: operations.isEmpty
          ? const Center(child: Text('No Operations grant Agent role access.'))
          : Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 420),
                  child: DropdownButtonFormField<String>(
                    // Keyed so that a route change replaces the field's first value.
                    key: ValueKey(operationId),
                    initialValue: operationId,
                    decoration: const InputDecoration(labelText: 'Operation'),
                    items: operations
                        .map(
                          (id) => DropdownMenuItem(value: id, child: Text(id)),
                        )
                        .toList(growable: false),
                    onChanged: _selectOperation,
                  ),
                ),
                const SizedBox(height: 8),
                OoFilterBar(
                  route: widget.route,
                  onRoute: widget.onRoute,
                  padding: EdgeInsets.zero,
                ),
                const SizedBox(height: 12),
                Row(
                  children: [
                    Expanded(
                      child: Text(
                        'Role purpose and policy',
                        style: Theme.of(context).textTheme.titleMedium,
                      ),
                    ),
                    if (canConfigure)
                      FilledButton.icon(
                        onPressed: () => _editRole(),
                        icon: const Icon(Icons.add),
                        label: const Text('Add role'),
                      ),
                  ],
                ),
                const SizedBox(height: 12),
                Expanded(
                  child: FutureBuilder<List<AgentRoleSummary>>(
                    future: _roles,
                    builder: (context, snapshot) {
                      if (snapshot.hasError) {
                        return Center(child: Text(snapshot.error.toString()));
                      }
                      if (!snapshot.hasData) {
                        return const Center(child: CircularProgressIndicator());
                      }
                      final roles = [
                        for (final role in snapshot.data!)
                          if (roleId == null || role.id == roleId) role,
                      ];
                      if (roles.isEmpty) {
                        return Center(
                          child: Text(
                            roleId == null
                                ? 'No Agent roles are configured.'
                                : 'Role $roleId is not configured in Operation '
                                      '${OperationNames.of('$operationId')}.',
                          ),
                        );
                      }
                      return ListView.separated(
                        itemCount: roles.length,
                        separatorBuilder: (_, _) => const SizedBox(height: 8),
                        itemBuilder: (context, index) {
                          final role = roles[index];
                          return Card(
                            child: ListTile(
                              title: Text(role.id),
                              subtitle: Text('${role.purpose}\n${role.policy}'),
                              isThreeLine: true,
                              trailing: canConfigure
                                  ? Wrap(
                                      children: [
                                        IconButton(
                                          tooltip: 'Edit ${role.id}',
                                          onPressed: () => _editRole(role),
                                          icon: const Icon(Icons.edit_outlined),
                                        ),
                                        if (!role.operationOverride &&
                                            widget.board.canManageRecords(
                                              'roles',
                                            ))
                                          IconButton(
                                            tooltip:
                                                'Edit every setting of ${role.id}',
                                            onPressed: () => unawaited(
                                              showRecordEditor(
                                                context,
                                                board: widget.board,
                                                kind: 'roles',
                                                recordKey: role.id,
                                              ),
                                            ),
                                            icon: const Icon(Icons.tune),
                                          ),
                                        if (role.operationOverride)
                                          IconButton(
                                            tooltip:
                                                'Remove ${role.id} override',
                                            onPressed: () =>
                                                _removeRole(role.id),
                                            icon: const Icon(
                                              Icons.delete_outline,
                                            ),
                                          ),
                                      ],
                                    )
                                  : null,
                            ),
                          );
                        },
                      );
                    },
                  ),
                ),
              ],
            ),
    );
  }
}

class AgentRoleEditorDialog extends StatefulWidget {
  const AgentRoleEditorDialog({
    required this.initial,
    required this.spec,
    super.key,
  });

  final AgentRoleSummary? initial;
  final RecordFormSpec spec;

  @override
  State<AgentRoleEditorDialog> createState() => _AgentRoleEditorDialogState();
}

class _AgentRoleEditorDialogState extends State<AgentRoleEditorDialog> {
  late final _model = widget.spec.model(widget.initial?.toJson() ?? const {});
  Map<String, String> _problems = const {};

  @override
  void dispose() {
    _model.dispose();
    super.dispose();
  }

  void _save() {
    final fields = _model.value();
    final problems = <String, String>{..._model.issues};
    for (final key in ['id', 'purpose', 'policy']) {
      final value = _model.text(key)?.trim() ?? '';
      if (value.isEmpty) problems[key] = 'Required';
      fields[key] = value;
    }
    if (problems.isNotEmpty) {
      setState(() => _problems = problems);
      return;
    }
    Navigator.of(context).pop(AgentRoleSummary.fromJson(fields));
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text(
      widget.initial == null ? 'Add Agent role' : 'Edit ${widget.initial!.id}',
    ),
    content: SizedBox(
      width: 560,
      child: SingleChildScrollView(
        child: OoFormView(
          model: _model,
          problems: _problems,
          unavailable: {
            if (widget.initial != null)
              'id': 'The ID of an existing Agent role cannot be changed.',
          },
        ),
      ),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.of(context).pop(),
        child: const Text('Cancel'),
      ),
      FilledButton(onPressed: _save, child: const Text('Save')),
    ],
  );
}
