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
    if (operations.isEmpty) {
      return const Center(
        child: Text('No Operations grant Mission creation access.'),
      );
    }
    const about =
        'An Agent asks to start this work; none of it runs until you approve it.';
    return OoListPage(
      bar: OoListBar<void>(
        route: widget.route,
        onRoute: widget.onRoute,
        searchable: false,
        hidden: const ['operation_id'],
        count: ooOperationSaid(context, operationId),
        tools: [
          if (operations.length > 1)
            OoOneOperation(
              all: operations,
              shown: operationId,
              pick: _selectOperation,
            ),
          ...ooAboutTool(context, 'proposals', about),
          ToolButton(
            icon: Icons.refresh,
            tooltip: 'Refresh proposals',
            onPressed: () {
              if (operationId == null || _deciding) return;
              setState(() {
                _proposals = widget.board.loadMissionProposals(operationId);
              });
            },
          ),
        ],
      ),
      notes: [
        ...ooAboutNote(context, about),
        if (widget.board.demo && !onPhone(context))
          const Padding(
            padding: EdgeInsets.symmetric(horizontal: 24),
            child: Align(
              alignment: AlignmentDirectional.centerStart,
              child: Chip(label: Text('Demo data: decisions are off')),
            ),
          ),
      ],
      body: (_) => Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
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
                  return OoEmptyState(
                    icon: OoIconName.briefings,
                    title: itemId == null
                        ? 'No pending Mission proposals.'
                        : 'No pending Mission proposal $itemId in Operation '
                              '${OperationNames.of('$operationId')}.',
                    body:
                        'An Agent proposes a Mission here, and it runs only '
                        'once you approve it.',
                  );
                }
                return ListView.separated(
                  padding: ooListPadding(context),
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
                              style: Theme.of(context).textTheme.titleMedium,
                            ),
                            const SizedBox(height: 8),
                            SelectableText(revealInvisible(proposal.body)),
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
                              null => [const Text('Vetting: not finished')],
                              [] => [const Text('Vetting: nothing found')],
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
                                  onPressed: _deciding || widget.board.demo
                                      ? null
                                      : () => _decide(proposal, approve: false),
                                  icon: const Icon(Icons.close),
                                  label: const Text('Reject'),
                                ),
                                FilledButton.icon(
                                  onPressed: _deciding || widget.board.demo
                                      ? null
                                      : () => _decide(proposal, approve: true),
                                  icon: const Icon(Icons.playlist_add_check),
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
    this.tools = const [],
    super.key,
  });

  final MissionBoard board;

  /// An Agents route: its `operation_id` and `role`.
  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;

  /// More icons in the page's row, such as the way to the roster's roles.
  final List<Widget> tools;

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
    final saved = await showSpecFormDialog(
      context,
      title: role == null ? 'Add Agent role' : 'Edit ${role.id}',
      form: () => widget.board.loadRecordForm(
        'agent_roles',
        path:
            '/v1/user/operations/${Uri.encodeComponent(operationId)}/agent-role-form',
      ),
      value: role?.toJson() ?? const {},
      builder: (context, model) => CaneyForm(
        model: model,
        placeholder: OoFormModel.redacted,
        localPathPickers: false,
        unavailable: {
          if (role != null)
            'id': 'The ID of an existing Agent role cannot be changed.',
        },
        onSave: (_) async {
          final fields = model.value();
          final blank = <String, String>{};
          for (final key in ['id', 'purpose', 'policy']) {
            final value = model.text(key)?.trim() ?? '';
            if (value.isEmpty) blank[key] = 'Required';
            fields[key] = value;
          }
          if (blank.isNotEmpty) return blank;
          try {
            await widget.board.saveAgentRole(
              operationId,
              AgentRoleSummary.fromJson(fields),
            );
          } on Object catch (error) {
            return {'': error is StateError ? error.message : error.toString()};
          }
          return const {};
        },
      ),
    );
    if (saved != true || !mounted) return;
    setState(() {
      _roles = widget.board.loadAgentRoles(operationId);
    });
    OoNotice.of(context).show('Agent role saved.');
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
      if (!mounted) return;
      setState(() {
        _roles = widget.board.loadAgentRoles(operationId);
      });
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
    if (operations.isEmpty) {
      return const Center(
        child: Text('No Operations grant Agent role access.'),
      );
    }
    return OoListPage(
      action: canConfigure
          ? (label: 'Add role', icon: Icons.add, onPressed: () => _editRole())
          : null,
      bar: OoListBar<void>(
        route: widget.route,
        onRoute: widget.onRoute,
        searchable: false,
        hidden: const ['operation_id'],
        count: ooOperationSaid(context, operationId),
        tools: [
          if (operations.length > 1)
            OoOneOperation(
              all: operations,
              shown: operationId,
              pick: _selectOperation,
            ),
          ...widget.tools,
        ],
      ),
      body: (context) => FutureBuilder<List<AgentRoleSummary>>(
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
            padding: ooListPadding(context),
            itemCount: roles.length,
            separatorBuilder: (_, _) => const SizedBox(height: 8),
            itemBuilder: (context, index) {
              final role = roles[index];
              final actions = canConfigure
                  ? Wrap(
                      children: [
                        IconButton(
                          tooltip: 'Edit ${role.id}',
                          onPressed: () => _editRole(role),
                          icon: const Icon(Icons.edit_outlined),
                        ),
                        if (!role.operationOverride &&
                            widget.board.canManageRecords('roles'))
                          IconButton(
                            tooltip: 'Edit every setting of ${role.id}',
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
                            tooltip: 'Remove ${role.id} override',
                            onPressed: () => _removeRole(role.id),
                            icon: const Icon(Icons.delete_outline),
                          ),
                      ],
                    )
                  : null;
              return BriefCard(
                id: 'role-$operationId-${role.id}',
                brief: ItemBrief(
                  name: role.id,
                  rest: [role.purpose],
                  end: role.operationOverride ? 'override' : null,
                ),
                wide: Card(
                  child: ListTile(
                    title: Text(role.id),
                    subtitle: Text('${role.purpose}\n${role.policy}'),
                    isThreeLine: true,
                    trailing: actions,
                  ),
                ),
                footer: actions,
                child: Text('${role.purpose}\n${role.policy}'),
              );
            },
          );
        },
      ),
    );
  }
}
