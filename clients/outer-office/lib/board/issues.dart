// The documents of a Mission, its reviews and its linked issues.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

extension MissionBoardBoardIssues on MissionBoard {
  /// The document at [path], a gateway document route: Markdown with its frontmatter and the
  /// references resolved for this reader.
  Future<OoDocument> loadDocument(String path) async {
    if (demo) {
      return demoDocument(path) ??
          (throw StateError('Preview has no document there.'));
    }
    final response = await _userRequest(
      'GET',
      path,
      headers: {'accept': 'application/json'},
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the document.',
      );
    }
    return OoDocument.fromJson(
      jsonDecode(utf8.decode(response.bodyBytes)) as Map<String, dynamic>,
    );
  }

  /// A charge's report; a Station's is the charge `station:<id>`.
  Future<OoDocument> loadChargeDocument(String scope) =>
      loadDocument('/v1/user/charges/${Uri.encodeComponent(scope)}/document');

  /// Each gate's review of a Mission; none in preview.
  Future<List<MissionReviewSummary>> loadMissionReviews(
    String operationId,
    String missionId,
  ) async {
    if (demo) return const [];
    final response = await _userRequest(
      'GET',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}'
          '/missions/${Uri.encodeComponent(missionId)}/reviews',
    );
    if (response.statusCode == 404) return const [];
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the reviews.',
      );
    }
    return (jsonDecode(response.body) as List<dynamic>)
        .map(
          (review) =>
              MissionReviewSummary.fromJson(review as Map<String, dynamic>),
        )
        .toList();
  }

  /// Decides over a Mission's review panel: `pass`, `redo` or `refuse`, with a reason.
  Future<void> overruleReview(
    String operationId,
    String missionId,
    String gate,
    String decision,
    String reason,
  ) async {
    if (demo) throw StateError('Deciding a review is unavailable in preview.');
    final response = await _userRequest(
      'POST',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}'
          '/missions/${Uri.encodeComponent(missionId)}/reviews/'
          '${Uri.encodeComponent(gate)}/overrule',
      body: {'decision': decision, 'reason': reason},
    );
    if (response.statusCode >= 300) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the decision.',
      );
    }
  }

  String _missionIssuesPath(String operationId, String missionId) =>
      '/v1/user/operations/${Uri.encodeComponent(operationId)}'
      '/missions/${Uri.encodeComponent(missionId)}/issues';

  Future<void> _issueWrite(
    String method,
    String path, {
    Object? body,
    required String refused,
  }) async {
    if (demo) throw StateError('Writing to issues is unavailable in preview.');
    final response = await _userRequest(method, path, body: body);
    if (response.statusCode >= 300) {
      throw GatewayRefused(response.statusCode, refused);
    }
  }

  /// Links an issue, named `TRACKER:ITEM`, to a Mission.
  Future<void> linkIssue(String operationId, String missionId, String issue) =>
      _issueWrite(
        'POST',
        _missionIssuesPath(operationId, missionId),
        body: {'issue': issue},
        refused: 'The gateway refused the link.',
      );

  Future<void> unlinkIssue(
    String operationId,
    String missionId,
    String issue,
  ) => _issueWrite(
    'DELETE',
    '${_missionIssuesPath(operationId, missionId)}/${Uri.encodeComponent(issue)}',
    refused: 'The gateway refused to unlink the issue.',
  );

  /// Accepts a link an Agent proposed.
  Future<void> acceptIssue(
    String operationId,
    String missionId,
    String issue,
  ) => _issueWrite(
    'POST',
    '${_missionIssuesPath(operationId, missionId)}/'
        '${Uri.encodeComponent(issue)}/accept',
    refused: 'The gateway refused to accept the link.',
  );

  /// Posts a comment under the Operation's identity, with this person's name in a footer.
  Future<void> commentOnIssue(
    String operationId,
    String missionId,
    String issue,
    String body,
  ) => _issueWrite(
    'POST',
    '${_missionIssuesPath(operationId, missionId)}/'
        '${Uri.encodeComponent(issue)}/comments',
    body: {'body': body},
    refused: 'The gateway refused the comment.',
  );

  Future<void> closeIssue(String operationId, String missionId, String issue) =>
      _issueWrite(
        'POST',
        '${_missionIssuesPath(operationId, missionId)}/'
            '${Uri.encodeComponent(issue)}/update',
        body: {'close': true},
        refused: 'The gateway refused to close the issue.',
      );

  /// What Agents asked to create in an Operation.
  Future<List<IssueProposalSummary>> loadIssueProposals(
    String operationId,
  ) async {
    if (demo) return const [];
    final response = await _userRequest(
      'GET',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}/issue-proposals',
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the issue proposals.',
      );
    }
    return (jsonDecode(response.body) as List<dynamic>)
        .map(
          (proposal) =>
              IssueProposalSummary.fromJson(proposal as Map<String, dynamic>),
        )
        .toList(growable: false);
  }

  /// Approves or rejects what an Agent asked to create.
  Future<void> decideIssueProposal(
    String operationId,
    String proposalId, {
    required bool approve,
    bool markReady = false,
  }) => _issueWrite(
    'POST',
    '/v1/user/operations/${Uri.encodeComponent(operationId)}/issue-proposals/'
        '${Uri.encodeComponent(proposalId)}/${approve ? 'approve' : 'reject'}',
    body: approve ? {'mark_ready': markReady} : const <String, Object?>{},
    refused: 'The gateway refused the decision.',
  );
}
