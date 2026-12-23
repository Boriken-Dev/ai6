import 'dart:async';
import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../held/held_briefs_page.dart' show revealInvisible;
import '../keys/keys_section.dart' show KeysApi;
import '../main.dart';
import '../routes/oo_route.dart';
import '../shell/attention_summary.dart';
import '../shell/missions_board.dart';
import '../shell/missions_table.dart';
import '../shell/oo_empty.dart';
import '../shell/oo_freshness.dart';
import '../shell/oo_notices.dart';
import '../shell/oo_shell.dart';
import '../shell/top_bar.dart' show attentionIcon;
import '../theme/oo_icon.dart';
import '../theme/oo_theme.dart';
import 'demo_tasks.dart';
import 'tasks_models.dart';

/// The label every card of an outside assistant's proposal carries.
const proposedByAssistant = 'Proposed by your assistant, outside AI6';

/// The note a card carries when Confirm reads nothing again.
const notRecheckedNote = 'Not re-checked at Confirm';

/// Reads and answers what an assistant queued and proposed, through the gateway.
class TasksApi {
  const TasksApi(this.board);

  final MissionBoard board;

  /// `GET /v1/user/tasks`.
  Future<TasksRead> tasks() async {
    final response = await board.accessRequest('GET', '/v1/user/tasks');
    if (response.statusCode != 200) {
      throw StateError('Universal Exports did not answer the tasks read.');
    }
    return TasksRead.fromJson(
      jsonDecode(utf8.decode(response.bodyBytes)) as Map<String, dynamic>,
    );
  }

  /// `GET /v1/user/assistant/proposals`; none where the gateway serves no assistant.
  Future<List<AssistantProposal>> proposals() async {
    final response = await board.accessRequest(
      'GET',
      '/v1/user/assistant/proposals',
    );
    if (response.statusCode == 404 || response.statusCode == 403) {
      return const [];
    }
    if (response.statusCode != 200) {
      throw StateError('Universal Exports did not answer the proposals read.');
    }
    return [
      for (final item
          in jsonDecode(utf8.decode(response.bodyBytes)) as List<dynamic>)
        AssistantProposal.fromJson(item as Map<String, dynamic>),
    ];
  }

  /// `POST /v1/user/assistant/proposals/{id}/confirm`, naming the digest of the card shown.
  Future<ProposalConfirmed> confirm(AssistantProposal proposal) async {
    final response = await board.accessRequest(
      'POST',
      '/v1/user/assistant/proposals/${Uri.encodeComponent(proposal.id)}/confirm',
      body: {'digest': proposal.digest},
    );
    switch (response.statusCode) {
      case 200:
        return ProposalConfirmed.fromJson(
          jsonDecode(utf8.decode(response.bodyBytes)) as Map<String, dynamic>,
        );
      case 404:
        throw StateError('The proposal is no longer waiting.');
      case 409:
        throw StateError(
          'The proposal has expired; ask the assistant to propose it again.',
        );
      default:
        throw StateError('The gateway refused the Confirm.');
    }
  }

  /// The person's keys by ID and name, for a card's origin line; none when the keys cannot be
  /// read, and the card then names the ID alone.
  Future<Map<String, String>> keyNames() async {
    try {
      return {for (final key in await KeysApi(board).list()) key.id: key.name};
    } on Object {
      return const {};
    }
  }

  /// `DELETE /v1/user/assistant/proposals/{id}`.
  Future<void> cancel(AssistantProposal proposal) async {
    final response = await board.accessRequest(
      'DELETE',
      '/v1/user/assistant/proposals/${Uri.encodeComponent(proposal.id)}',
    );
    if (response.statusCode != 200 && response.statusCode != 404) {
      throw StateError('The gateway refused to cancel the proposal.');
    }
  }
}

/// What an assistant queued for the person, and what waits on them: the Missions Moneypenny or
/// an assistant outside AI6 queued, then the attention items and the assistant's proposals.
///
/// It reads when it opens and when asked; nothing here runs on a timer, and nothing notifies.
class TasksPage extends StatefulWidget {
  const TasksPage({
    required this.board,
    required this.route,
    required this.onRoute,
    super.key,
  });

  final MissionBoard board;
  final OoRoute route;
  final ValueChanged<OoRoute> onRoute;

  @override
  State<TasksPage> createState() => _TasksPageState();
}

class _TasksPageState extends State<TasksPage> {
  TasksRead? _tasks;
  List<AssistantProposal> _proposals = const [];
  Object? _error;
  bool _loading = true;

  /// What the last Confirm of a card answered, by proposal ID.
  final _notes = <String, String>{};
  final _busy = <String>{};

  MissionBoard get board => widget.board;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      if (board.demo) {
        final sample = DemoTasks.of(board);
        if (!mounted) return;
        setState(() {
          _tasks = sample.read;
          _proposals = _demoProposals ??= sample.proposals;
          _keyNames = DemoTasks.keyNames;
          _loading = false;
        });
        return;
      }
      final api = TasksApi(board);
      final results = await Future.wait([
        api.tasks(),
        api.proposals(),
        api.keyNames(),
      ]);
      if (!mounted) return;
      setState(() {
        _tasks = results[0] as TasksRead;
        _proposals = results[1] as List<AssistantProposal>;
        _keyNames = results[2] as Map<String, String>;
        _loading = false;
      });
    } on Object catch (error) {
      if (!mounted) return;
      setState(() {
        _error = error;
        _loading = false;
      });
    }
  }

  /// The proposals of the preview, kept while the page lives so a Cancel shows.
  List<AssistantProposal>? _demoProposals;

  /// The names of the person's keys, by ID, for the card's origin line.
  Map<String, String> _keyNames = const {};

  String _originOf(AssistantProposal proposal) {
    final id = proposal.origin.id;
    if (proposal.origin.kind == 'session') {
      return 'Proposed through a session token ($id).';
    }
    final name = _keyNames[id];
    return name == null
        ? 'Proposed through a key ($id).'
        : 'Proposed through the key "$name" ($id).';
  }

  void _say(String text) => OoNotice.of(context).show(text);

  Future<void> _confirm(AssistantProposal proposal) async {
    setState(() => _busy.add(proposal.id));
    try {
      final ProposalConfirmed answer;
      if (board.demo) {
        answer = DemoTasks.confirmed(proposal);
      } else {
        answer = await TasksApi(board).confirm(proposal);
      }
      if (!mounted) return;
      setState(() {
        switch (answer.status) {
          case ConfirmStatus.changed:
            // Nothing ran: the new card replaces the one shown, and the next Confirm names
            // its digest.
            _proposals = [
              for (final held in _proposals)
                if (held.id == proposal.id) answer.proposal else held,
            ];
            _notes[proposal.id] = answer.result ?? 'What confirming does has changed. Read this card, then confirm again.';
          case ConfirmStatus.done || ConfirmStatus.held:
            _proposals = [
              for (final held in _proposals)
                if (held.id != proposal.id) held,
            ];
            _say(
              answer.status == ConfirmStatus.done
                  ? 'Confirmed: done.'
                  : 'Confirmed: ${answer.result ?? 'nothing was applied.'}',
            );
          case ConfirmStatus.failed:
            _notes[proposal.id] = answer.result ?? 'It could not be applied.';
        }
      });
      if (answer.status == ConfirmStatus.done && !board.demo) {
        unawaited(_load());
        unawaited(board.refresh());
      }
      // Shown once, as Moneypenny's chat does: only this dialog holds it, and it goes with the
      // dialog (Done, the page left, another address, a sign-out).
      if (answer.secret case final secret? when mounted) {
        await showDialog<void>(
          context: context,
          barrierDismissible: false,
          builder: (context) => _PasswordDialog(secret: secret),
        );
      }
    } on Object catch (error) {
      if (mounted) _say(error.toString().replaceFirst('Bad state: ', ''));
    } finally {
      if (mounted) setState(() => _busy.remove(proposal.id));
    }
  }

  Future<void> _cancel(AssistantProposal proposal) async {
    setState(() => _busy.add(proposal.id));
    try {
      if (!board.demo) await TasksApi(board).cancel(proposal);
      if (!mounted) return;
      setState(() {
        _proposals = [
          for (final held in _proposals)
            if (held.id != proposal.id) held,
        ];
      });
      _say('Proposal cancelled.');
      if (!board.demo) unawaited(board.refresh());
    } on Object catch (error) {
      if (mounted) _say(error.toString().replaceFirst('Bad state: ', ''));
    } finally {
      if (mounted) setState(() => _busy.remove(proposal.id));
    }
  }

  @override
  Widget build(BuildContext context) {
    final tasks = _tasks;
    if (tasks == null) {
      if (_loading) return const Center(child: CircularProgressIndicator());
      return OoEmptyState(
        icon: OoIconName.missions,
        title: 'Tasks could not be read.',
        body: _error?.toString().replaceFirst('Bad state: ', '') ?? '',
        action: ('Try again', _load),
      );
    }
    final tokens = OoTokens.of(context);
    // An assistant's proposals are cards with Confirm, below; their attention items would
    // list the same thing twice.
    final waiting = [
      for (final item in tasks.waiting)
        if (item.kind != 'assistant_proposal') item,
    ];
    final groups = [for (final task in tasks.queued) task.mission];
    final tableHeight = (groups.length * 56 + 150).clamp(220, 460).toDouble();
    return ListView(
      padding: const EdgeInsets.fromLTRB(24, 16, 24, 36),
      children: [
        Row(
          children: [
            Expanded(
              child: Text(
                'Missions Moneypenny or an assistant outside AI6 queued for you, '
                'and what waits for your decision.',
                style: Theme.of(context).textTheme.bodyMedium
                    ?.copyWith(color: tokens.muted),
              ),
            ),
            TextButton.icon(
              key: const ValueKey('tasks-refresh'),
              onPressed: _loading ? null : _load,
              icon: const Icon(Icons.refresh, size: 18),
              label: const Text('Refresh'),
            ),
          ],
        ),
        if (board.demo) const DemoBanner(),
        const SizedBox(height: 8),
        Text('QUEUED FOR YOU', style: ooSectionLabel(context)),
        const SizedBox(height: 8),
        if (groups.isEmpty)
          const Padding(
            padding: EdgeInsets.symmetric(vertical: 12),
            child: Text('Nothing has been queued for you.'),
          )
        else
          SizedBox(
            key: const ValueKey('tasks-queued'),
            height: tableHeight,
            child: MissionsTable(
              board: board,
              missions: groups,
              route: widget.route,
              onRoute: widget.onRoute,
              onDetails: (mission) => widget.onRoute(
                const OoRoute(OoPage.missions)
                    .withField('operation_id', mission.operationId)
                    .withField('mission_id', mission.missionId),
              ),
              via: {
                for (final task in tasks.queued)
                  (task.mission.operationId, task.mission.missionId):
                      task.via.label,
              },
            ),
          ),
        if (tasks.queuedOmitted > 0)
          Text(
            '${tasks.queuedOmitted} more are not shown.',
            style: TextStyle(color: tokens.muted),
          ),
        const SizedBox(height: 24),
        Text('WAITING ON YOU', style: ooSectionLabel(context)),
        const SizedBox(height: 8),
        for (final proposal in _proposals)
          Padding(
            padding: const EdgeInsets.only(bottom: 12),
            child: AssistantProposalCard(
              key: ValueKey('proposal-${proposal.id}'),
              proposal: proposal,
              origin: _originOf(proposal),
              note: _notes[proposal.id],
              busy: _busy.contains(proposal.id),
              onConfirm: () => _confirm(proposal),
              onCancel: () => _cancel(proposal),
            ),
          ),
        for (final item in waiting)
          _WaitingRow(item: item, onRoute: widget.onRoute),
        if (_proposals.isEmpty && waiting.isEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 12),
            child: Text(
              tasks.complete ? 'Nothing waits on you.' : 'Nothing found in what loaded; some sources could not be read.',
            ),
          ),
        if (tasks.waitingOmitted > 0)
          Text(
            '${tasks.waitingOmitted} more are not shown.',
            style: TextStyle(color: tokens.muted),
          ),
      ],
    );
  }
}

/// One attention item that waits on the person, as the bell lists it; it opens its page.
class _WaitingRow extends StatelessWidget {
  const _WaitingRow({required this.item, required this.onRoute});

  final AttentionEntry item;
  final ValueChanged<OoRoute> onRoute;

  @override
  Widget build(BuildContext context) {
    final tokens = OoTokens.of(context);
    final status = switch (item.condition) {
      AttentionCondition.current => null,
      AttentionCondition.historical => 'Historical, no longer current',
      AttentionCondition.unverified => 'Could not confirm it still holds',
    };
    final route = item.route;
    return ListTile(
      key: ValueKey('waiting-${item.id}'),
      leading: IconTheme.merge(
        data: IconThemeData(color: tokens.warning, size: 20),
        child: OoIcon(attentionIcon(item.kind)),
      ),
      title: Text(revealInvisible(item.title)),
      subtitle: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [if (status != null) Text(status), OoTime(item.since)],
      ),
      onTap: route == null ? null : () => onRoute(route),
    );
  }
}

/// What an assistant outside AI6 proposed, as the person reads it before Confirm.
///
/// The summary and the request are the assistant's own words: invisible characters are
/// shown, and nothing in them is followed. Confirm names this card's digest, so a card the
/// person has not seen is never confirmed.
class AssistantProposalCard extends StatefulWidget {
  const AssistantProposalCard({
    required this.proposal,
    required this.onConfirm,
    required this.onCancel,
    this.origin = '',
    this.note,
    this.busy = false,
    super.key,
  });

  final AssistantProposal proposal;
  final VoidCallback onConfirm;
  final VoidCallback onCancel;

  /// Which key or session token proposed it, in words.
  final String origin;

  /// What the last Confirm said when it ran nothing, such as why the card changed.
  final String? note;

  /// A new password the change made, shown once.
  final bool busy;

  @override
  State<AssistantProposalCard> createState() => _AssistantProposalCardState();
}

/// How many lines of a request's body a card shows before the rest waits behind a button.
const proposalBodyLines = 12;

class _AssistantProposalCardState extends State<AssistantProposalCard> {
  /// Whether the person opened the rest of a long body.
  bool _opened = false;

  @override
  void didUpdateWidget(AssistantProposalCard oldWidget) {
    super.didUpdateWidget(oldWidget);
    // A new card is read again from its top.
    if (oldWidget.proposal.digest != widget.proposal.digest) _opened = false;
  }

  @override
  Widget build(BuildContext context) {
    final proposal = widget.proposal;
    final onConfirm = widget.onConfirm;
    final onCancel = widget.onCancel;
    final note = widget.note;
    final busy = widget.busy;
    final tokens = OoTokens.of(context);
    final theme = Theme.of(context).textTheme;
    final shown = proposal.body == null
        ? null
        : revealInvisible(
            const JsonEncoder.withIndent('  ').convert(proposal.body),
          );
    final lines = shown?.split('\n') ?? const <String>[];
    final hidden = lines.length - proposalBodyLines;
    // Confirm is for a card read to its end.
    final unread = hidden > 0 && !_opened;
    final body = shown == null
        ? null
        : unread
        ? lines.take(proposalBodyLines).join('\n')
        : shown;
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Wrap(
              spacing: 8,
              runSpacing: 4,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                Text(proposedByAssistant, style: ooSectionLabel(context)),
                if (proposal.exposed)
                  Chip(
                    key: const ValueKey('proposal-exposed'),
                    label: const Text('Exposed'),
                    visualDensity: VisualDensity.compact,
                    avatar: Icon(
                      Icons.visibility,
                      size: 16,
                      color: tokens.warning,
                    ),
                  ),
                if (proposal.expired)
                  const Chip(
                    key: ValueKey('proposal-expired'),
                    label: Text('Expired'),
                    visualDensity: VisualDensity.compact,
                  ),
              ],
            ),
            const SizedBox(height: 8),
            Text(revealInvisible(proposal.summary), style: theme.titleSmall),
            const SizedBox(height: 4),
            Text(
              '${proposal.method} ${revealInvisible(proposal.path)}',
              style: theme.bodySmall?.copyWith(fontFamily: 'monospace'),
            ),
            if (body != null)
              Padding(
                padding: const EdgeInsets.only(top: 4),
                child: SelectableText(
                  body,
                  key: const ValueKey('proposal-body'),
                  style: theme.bodySmall?.copyWith(fontFamily: 'monospace'),
                ),
              ),
            if (unread)
              TextButton(
                key: const ValueKey('proposal-more'),
                onPressed: () => setState(() => _opened = true),
                child: Text('$hidden more lines'),
              ),
            if (widget.origin.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 4),
                child: Text(
                  widget.origin,
                  key: const ValueKey('proposal-origin'),
                  style: theme.bodySmall?.copyWith(color: tokens.muted),
                ),
              ),
            if (proposal.needs.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 4),
                child: Text(
                  'Needs ${proposal.needs}',
                  style: theme.bodySmall?.copyWith(color: tokens.muted),
                ),
              ),
            if (!proposal.rechecked)
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: Text(
                  notRecheckedNote,
                  key: const ValueKey('proposal-not-rechecked'),
                  style: theme.bodySmall?.copyWith(color: tokens.warning),
                ),
              ),
            Padding(
              padding: const EdgeInsets.only(top: 6),
              child: Wrap(
                spacing: 12,
                children: [
                  OoTime(proposal.createdAt, prefix: 'Proposed '),
                  if (proposal.expiresAt != null)
                    OoTime(
                      proposal.expiresAt,
                      prefix: proposal.expired ? 'Expired ' : 'Expires ',
                    ),
                ],
              ),
            ),
            if (note != null)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text(
                  note,
                  key: const ValueKey('proposal-note'),
                  style: theme.bodyMedium?.copyWith(color: tokens.warning),
                ),
              ),
            const SizedBox(height: 12),
            Wrap(
              spacing: 8,
              children: [
                FilledButton(
                  key: const ValueKey('proposal-confirm'),
                  onPressed: busy || proposal.expired || unread
                      ? null
                      : onConfirm,
                  child: Text(note == null ? 'Confirm' : 'Confirm this card'),
                ),
                OutlinedButton(
                  key: const ValueKey('proposal-cancel'),
                  onPressed: busy ? null : onCancel,
                  child: const Text('Cancel'),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

/// A password a Confirm set, shown once. Only this dialog holds it; closing it drops it.
class _PasswordDialog extends StatelessWidget {
  const _PasswordDialog({required this.secret});

  final String secret;

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('New password'),
    content: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Text(
          'Shown once, only to you. Copy it now; it is not kept anywhere.',
        ),
        const SizedBox(height: 12),
        SelectableText(secret),
      ],
    ),
    actions: [
      TextButton(
        onPressed: () => Clipboard.setData(ClipboardData(text: secret)),
        child: const Text('Copy'),
      ),
      FilledButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('Done'),
      ),
    ],
  );
}
