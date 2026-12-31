import 'package:flutter/foundation.dart';

import '../main.dart';
import '../shell/attention_summary.dart';
import '../shell/missions_board.dart';
import '../wire/enums.g.dart';

export '../wire/enums.g.dart' show ConfirmStatus;

/// Through which door a Mission was queued, as `GET /v1/missions?via=` takes it.
enum QueuedVia {
  moneypenny('moneypenny', 'Moneypenny'),
  assistant('assistant', 'An assistant outside AI6');

  const QueuedVia(this.word, this.label);

  /// The word the gateway uses.
  final String word;

  /// What the person reads.
  final String label;

  static QueuedVia? named(Object? word) {
    for (final via in values) {
      if (via.word == word) return via;
    }
    return null;
  }
}

/// One Mission an assistant queued for the person, from `GET /v1/user/tasks`.
@immutable
class QueuedTask {
  const QueuedTask({
    required this.mission,
    required this.via,
    required this.state,
    required this.updated,
  });

  /// [json] is one `queued` entry: `{mission, state, updated, via, route?, link?}`.
  factory QueuedTask.fromJson(Map<String, dynamic> json) {
    final mission = json['mission'] as Map<String, dynamic>;
    final runs = [
      for (final run in mission['runs'] as List<dynamic>? ?? const [])
        RunSummary.fromJson(run as Map<String, dynamic>),
    ];
    final pending = mission['pending'];
    return QueuedTask(
      mission: MissionGroup(
        operationId: mission['operation_id'] as String,
        missionId: mission['mission_id'] as String,
        runs: runs,
        pending: pending is Map<String, dynamic>
            ? PendingMission.fromJson(pending)
            : null,
      ),
      via: QueuedVia.named(json['via']) ?? QueuedVia.assistant,
      state: json['state'] as String? ?? 'queued',
      updated: (json['updated'] as num?)?.toDouble(),
    );
  }

  final MissionGroup mission;
  final QueuedVia via;
  final String state;

  /// When it last changed, as Unix seconds.
  final double? updated;
}

/// The key or session token an assistant proposed through.
@immutable
class ProposalOrigin {
  const ProposalOrigin({required this.kind, required this.id});

  final String kind;
  final String id;
}

/// A proposal an assistant outside AI6 made, which waits for the person's Confirm.
@immutable
class AssistantProposal {
  const AssistantProposal({
    required this.id,
    required this.origin,
    required this.tool,
    required this.summary,
    required this.method,
    required this.path,
    required this.needs,
    required this.exposed,
    required this.expired,
    required this.digest,
    required this.rechecked,
    required this.createdAt,
    required this.expiresAt,
    this.body,
    this.opens,
  });

  /// [json] is `AssistantProposal` of `/v1/user/assistant/proposals`.
  factory AssistantProposal.fromJson(Map<String, dynamic> json) {
    final card = json['card'] as Map<String, dynamic>;
    final request = card['request'] as Map<String, dynamic>? ?? const {};
    final needs = card['needs'] as Map<String, dynamic>? ?? const {};
    final origin = json['origin'] as Map<String, dynamic>? ?? const {};
    return AssistantProposal(
      id: json['id'] as String,
      origin: ProposalOrigin(
        kind: origin['kind'] as String? ?? '',
        id: origin['id'] as String? ?? '',
      ),
      tool: card['tool'] as String? ?? '',
      summary: card['summary'] as String? ?? '',
      method: request['method'] as String? ?? '',
      path: request['path'] as String? ?? '',
      body: request['body'],
      needs: [
        if (needs['route_decides'] == true) 'the route decides',
        if (needs['action'] case final String action) action,
        if (needs['on'] case final String on when on.isNotEmpty) 'on $on',
      ].join(' '),
      opens: card['opens'] as String?,
      exposed: json['exposed'] as bool? ?? true,
      expired: json['status'] == 'expired',
      digest: json['digest'] as String,
      rechecked: json['rechecked'] as bool? ?? false,
      createdAt: (json['created_at'] as num?)?.toDouble(),
      expiresAt: (json['expires_at'] as num?)?.toDouble(),
    );
  }

  final String id;
  final ProposalOrigin origin;
  final String tool;

  /// What the assistant says it would do. Its own words: shown with invisible characters revealed.
  final String summary;
  final String method;
  final String path;

  /// The body of the request, as the gateway sends it.
  final Object? body;

  /// The authority Confirm needs, as words.
  final String needs;

  /// The page it opens, as an `app:` link.
  final String? opens;

  /// Whether what the assistant read is treated as exposed.
  final bool exposed;
  final bool expired;

  /// The digest of this card; Confirm must carry it back.
  final String digest;

  /// Whether Confirm reads the records again; false means the card says "not re-checked at
  /// Confirm".
  final bool rechecked;
  final double? createdAt;
  final double? expiresAt;
}

/// The answer to `POST /v1/user/assistant/proposals/{id}/confirm`.
@immutable
class ProposalConfirmed {
  const ProposalConfirmed({
    required this.status,
    this.word = '',
    required this.proposal,
    this.result,
    this.secret,
  });

  factory ProposalConfirmed.fromJson(Map<String, dynamic> json) =>
      ProposalConfirmed(
        status: ConfirmStatus.named(json['status']),
        word: json['status'] as String? ?? '',
        proposal: AssistantProposal.fromJson(
          json['proposal'] as Map<String, dynamic>,
        ),
        result: json['result'] as String?,
        secret: json['secret'] as String?,
      );

  /// `null` for an outcome this app does not know, which reads as [word].
  final ConfirmStatus? status;
  final String word;

  /// The new card when [status] is `changed`.
  final AssistantProposal proposal;
  final String? result;

  /// A new password the change made, shown once.
  final String? secret;
}

/// What `GET /v1/user/tasks` answers.
@immutable
class TasksRead {
  const TasksRead({
    required this.queued,
    required this.waiting,
    this.queuedOmitted = 0,
    this.waitingOmitted = 0,
    this.complete = false,
  });

  factory TasksRead.fromJson(Map<String, dynamic> json) => TasksRead(
    queued: [
      for (final task in json['queued'] as List<dynamic>? ?? const [])
        QueuedTask.fromJson(task as Map<String, dynamic>),
    ],
    waiting: [
      for (final item in json['waiting'] as List<dynamic>? ?? const [])
        AttentionEntry.fromJson({
          'checked_at': json['checked_at'] ?? 0,
          ...(item as Map<String, dynamic>),
        }),
    ],
    queuedOmitted: json['queued_omitted'] as int? ?? 0,
    waitingOmitted: json['waiting_omitted'] as int? ?? 0,
    complete: json['complete'] as bool? ?? false,
  );

  final List<QueuedTask> queued;

  /// What waits for the person: the gateway's attention items.
  final List<AttentionEntry> waiting;
  final int queuedOmitted;
  final int waitingOmitted;

  /// Whether every source was read: only then is an empty [waiting] a fact.
  final bool complete;
}
