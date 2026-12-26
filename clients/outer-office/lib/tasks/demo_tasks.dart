import '../main.dart';
import '../shell/oo_freshness.dart' show ooClock;
import '../shell/attention_summary.dart';
import 'tasks_models.dart';

/// The preview's sample for the Tasks page and the Missions chips: a Mission Moneypenny
/// queued, one an assistant outside AI6 queued, and two proposals waiting for Confirm.
class DemoTasks {
  const DemoTasks._(this.read, this.proposals);

  /// The Missions of the preview board that were queued through each door, by (Operation,
  /// Mission).
  static const via = <(String, String), QueuedVia>{
    ('G', 'mission-007'): QueuedVia.moneypenny,
    ('G', 'mission-021'): QueuedVia.assistant,
  };

  /// The names of the keys the sample proposals came through, by ID.
  static const keyNames = {'key-preview-assistant': 'Morning assistant'};

  /// The sample, built from the preview board's own Missions.
  factory DemoTasks.of(MissionBoard board) {
    final now = ooClock().millisecondsSinceEpoch / 1000;
    final groups = board.missionGroups();
    final queued = [
      for (final group in groups)
        if (via[(group.operationId, group.missionId)] case final door?)
          QueuedTask(
            mission: group,
            via: door,
            state: group.state,
            updated: group.updatedAt,
          ),
    ];
    return DemoTasks._(
      TasksRead(
        queued: queued,
        complete: true,
        waiting: [
          AttentionEntry(
            id: 'mission_proposal:G:proposal-preview-001',
            kind: 'mission_proposal',
            condition: AttentionCondition.current,
            title:
                'Mission proposal "Review the role catalog" waits for a decision '
                'in Operation harbor',
            scope: 'operation:G',
            checkedAt: now,
            since: now - 1200,
          ),
        ],
      ),
      [
        AssistantProposal(
          id: 'assistant-preview-001',
          origin: const ProposalOrigin(
            kind: 'key',
            id: 'key-preview-assistant',
          ),
          tool: 'propose_mission',
          summary: 'Queue a Mission in Operation harbor: summarise last week\'s failed Runs',
          method: 'POST',
          path: '/v1/user/operations/G/missions',
          body: const {
            'title': 'Summarise last week\'s failed Runs',
            'body': 'List each failed Run, its Agent and why it failed.',
          },
          needs: 'mission.create on operation:G',
          exposed: true,
          expired: false,
          digest: 'preview-digest-001',
          rechecked: true,
          createdAt: now - 600,
          expiresAt: now + 85800,
        ),
        AssistantProposal(
          id: 'assistant-preview-002',
          origin: const ProposalOrigin(kind: 'session', id: 'session-preview'),
          tool: 'propose_oo_preferences',
          summary: 'Change your Outer Office theme to a high-contrast one',
          method: 'PUT',
          path: '/v1/user/oo-preferences',
          needs: 'the route decides',
          exposed: true,
          expired: false,
          digest: 'preview-digest-002',
          rechecked: false,
          createdAt: now - 1800,
          expiresAt: now + 84600,
        ),
      ],
    );
  }

  final TasksRead read;
  final List<AssistantProposal> proposals;

  /// What Confirm answers in the preview: nothing runs, and the card is taken as done.
  static ProposalConfirmed confirmed(AssistantProposal proposal) =>
      ProposalConfirmed(
        status: ConfirmStatus.done,
        proposal: proposal,
        result: 'Preview: nothing was run.',
      );
}
