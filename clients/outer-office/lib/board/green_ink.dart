// Green ink: requests, answers and the classes a person authorizes.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

extension MissionBoardBoardGreenInk on MissionBoard {
  /// Operations whose green ink requests this account may decide (`approval.decide`).
  List<String> get greenInkOperations => _operationsWith('approval.decide');

  /// Operations whose `ask_person` questions this account may read and answer (`mission.read`).
  List<String> get greenInkQuestionOperations =>
      _operationsWith('mission.read');

  /// Operations whose green ink inbox this account may open (step approvals or questions).
  List<String> get greenInkInboxOperations =>
      ({...greenInkOperations, ...greenInkQuestionOperations}.toList()..sort());

  /// Operations whose class authorisations this account manages (`approval.class`).
  List<String> get classAuthorizationOperations =>
      _operationsWith('approval.class');

  Future<http.Response> _userRequest(
    String method,
    String path, {
    Object? body,
    Map<String, String>? headers,
  }) async {
    final token = accessToken;
    if (token == null) throw StateError('Sign in first.');
    final request = http.Request(method, apiOrigin.resolve(path))
      ..headers['authorization'] = 'Bearer $token';
    if (headers != null) request.headers.addAll(headers);
    if (body != null) {
      request.headers['content-type'] = 'application/json';
      request.body = jsonEncode(body);
    }
    return http.Response.fromStream(await _client.send(request));
  }

  /// Registered suites and their budgets for the trial queue dialog.
  Future<List<Map<String, dynamic>>> loadTrialSuites(String operationId) async {
    if (demo) return const [];
    final response = await _userRequest(
      'GET',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}/trial-suites',
    );
    if (response.statusCode != 200) {
      throw StateError('Could not read trial suites (${response.statusCode}).');
    }
    return (jsonDecode(response.body) as List<dynamic>)
        .cast<Map<String, dynamic>>();
  }

  /// Queues a case once the operator has seen and confirmed its budget.
  Future<String> queueSuiteTrial(
    String operationId,
    String agent,
    AgentRouteSummary route,
    String suite,
    String caseId,
  ) async {
    final response = await _userRequest(
      'POST',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}/trials',
      body: {
        'agent': agent,
        'route': {
          'handler': route.handler,
          'model': route.model,
          if (route.pool != null) 'pool': route.pool,
        },
        'work': {'kind': 'suite', 'suite': suite, 'case': caseId},
      },
    );
    if (response.statusCode != 202) {
      throw StateError('Could not queue the trial (${response.statusCode}).');
    }
    final result = jsonDecode(response.body) as Map<String, dynamic>;
    return (result['handle'] ?? result['mission_id']) as String;
  }

  /// Where an Operation's Sources are read on the web, to link what a reason names, read once
  /// each sign-in. Not knowing costs only the links.
  Future<List<SourcePageSummary>> loadSourcePages(String operationId) =>
      _sourcePages[operationId] ??= _readSourcePages(operationId);

  Future<List<SourcePageSummary>> _readSourcePages(String operationId) async {
    if (demo) {
      return const [
        SourcePageSummary(provider: 'github', web: 'https://github.com/o/n'),
      ];
    }
    try {
      final response = await _userRequest(
        'GET',
        '/v1/user/operations/${Uri.encodeComponent(operationId)}'
            '/green-ink/sources',
      );
      if (response.statusCode != 200) return const [];
      return [
        for (final page in jsonDecode(response.body) as List<dynamic>)
          SourcePageSummary.fromJson(page as Map<String, dynamic>),
      ];
    } on Object {
      return const [];
    }
  }

  /// The requests of an Operation a person rejected, the newest first.
  Future<List<ExpiredGreenInkSummary>> loadRejectedGreenInk(
    String operationId, {
    ValueChanged<String>? leftOut,
  }) async {
    if (demo) {
      return const [];
    }
    final response = await _userRequest(
      'GET',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}/green-ink/rejected',
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the rejected green ink.',
      );
    }
    _noteLeftOut(response, leftOut);
    return [
      for (final record in jsonDecode(response.body) as List<dynamic>)
        ExpiredGreenInkSummary.fromJson(record as Map<String, dynamic>),
    ];
  }

  Future<http.Response> _postGreenInk(
    String operationId,
    String requestId,
    String verb,
    Map<String, Object?> body, {
    String permission = 'approval.decide',
    required String conflictMessage,
    required String fallbackMessage,
  }) async {
    if (demo) {
      throw StateError('Green ink decisions are unavailable in preview.');
    }
    final http.Response response;
    try {
      response = await _userRequest(
        'POST',
        '/v1/user/operations/${Uri.encodeComponent(operationId)}'
            '/green-ink/${Uri.encodeComponent(requestId)}/$verb',
        body: body,
      );
    } on Object {
      // The post left and nothing came back: never a second one by itself.
      throw const GreenInkUnknown();
    }
    switch (response.statusCode) {
      case 200:
        return response;
      case 400:
        throw StateError(_whyRefused(response.body) ?? fallbackMessage);
      case 403:
        throw StateError('Your account lacks $permission in this Operation.');
      case 404 || 409:
        final moved = response.statusCode == 409
            ? GreenInkMoved.tryParse(_jsonOrNull(response.body))
            : null;
        if (moved != null) throw moved;
        throw StateError(_whyRefused(response.body) ?? conflictMessage);
      default:
        throw StateError(fallbackMessage);
    }
  }

  /// Opens a request that expired undecided or was rejected again: it waits for a decision, and its Mission with
  /// it.
  Future<void> rearmGreenInk({
    required String operationId,
    required String requestId,
    String? note,
  }) async {
    await _postGreenInk(
      operationId,
      requestId,
      'rearm',
      {'note': ?note},
      conflictMessage: 'The request is no longer an expired or rejected one.',
      fallbackMessage: 'The gateway refused to re-arm the request.',
    );
    await refresh();
  }

  /// Signs or refuses one request; an approval lasts `expiresInSecs` (one hour when null).
  Future<void> decideGreenInk({
    required String operationId,
    required String requestId,
    required int revision,
    required bool approve,
    int? expiresInSecs,
    String? note,
    String? option,
    Map<String, Object?>? answers,
  }) async {
    await _postGreenInk(
      operationId,
      requestId,
      approve ? 'approve' : 'reject',
      approve
          ? {
              'revision': revision,
              'expires_in_secs': ?expiresInSecs,
              'note': ?note,
              'option': ?option,
              'answers': ?answers,
            }
          : {'revision': revision, 'reason': ?note},
      conflictMessage: 'The request was already decided or has expired.',
      fallbackMessage: 'The gateway refused the green ink decision.',
    );
    await refresh();
  }

  /// Sends a waiting request back to its Agent to revise and ask again.
  Future<GreenInkRequestSummary> reworkGreenInk({
    required String operationId,
    required String requestId,
    required int revision,
    required String note,
  }) async {
    final response = await _postGreenInk(
      operationId,
      requestId,
      'rework',
      {'revision': revision, 'note': note},
      conflictMessage: 'The request cannot be sent back right now.',
      fallbackMessage: 'The gateway refused to send the request back.',
    );
    final updated = GreenInkRequestSummary.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
    await refresh();
    return updated;
  }

  /// Sends a message to the Agent on a waiting request without deciding it.
  Future<GreenInkRequestSummary> sayGreenInk({
    required String operationId,
    required String requestId,
    required int revision,
    required String text,
  }) async {
    final response = await _postGreenInk(
      operationId,
      requestId,
      'say',
      {'revision': revision, 'text': text},
      conflictMessage: 'The request cannot take a message right now.',
      fallbackMessage: 'The gateway refused the message on the request.',
    );
    final updated = GreenInkRequestSummary.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
    await refresh();
    return updated;
  }

  /// Submits typed form answers to an `ask_person` question or a green-ink request with a form.
  Future<void> answerGreenInk({
    required String operationId,
    required String requestId,
    required int revision,
    required Map<String, Object?> answers,
    int? expiresInSecs,
    String? note,
    String? option,
  }) async {
    await _postGreenInk(
      operationId,
      requestId,
      'answer',
      {
        'revision': revision,
        'answers': answers,
        'expires_in_secs': ?expiresInSecs,
        'note': ?note,
        'option': ?option,
      },
      permission: 'mission.read',
      conflictMessage:
          'The question or request was already decided or has expired.',
      fallbackMessage: 'The gateway refused the answers.',
    );
    await refresh();
  }

  /// An Operation's class authorisations, oldest first.
  Future<List<ClassAuthorizationSummary>> loadClassAuthorizations(
    String operationId,
  ) async {
    if (demo) {
      return [
        ClassAuthorizationSummary(
          id: 'class-preview',
          kinds: const ['push'],
          targetPattern: 'origin:refs/heads/ai6/*',
          agents: const ['007'],
          roles: const [],
          clearanceMin: 'field',
          maxUses: 10,
          uses: 3,
          expiresAt: _demoNow() + 82_800,
          signer: 'operator-007',
        ),
      ];
    }
    final response = await _userRequest(
      'GET',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}/class-authorizations',
    );
    if (response.statusCode != 200) {
      throw StateError('The gateway refused class authorisations.');
    }
    return [
      for (final record in jsonDecode(response.body) as List<dynamic>)
        ClassAuthorizationSummary.fromJson(record as Map<String, dynamic>),
    ];
  }

  Future<void> revokeClassAuthorization({
    required String operationId,
    required String id,
  }) async {
    if (demo) throw StateError('Revoking is unavailable in preview.');
    final response = await _userRequest(
      'DELETE',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}'
          '/class-authorizations/${Uri.encodeComponent(id)}',
    );
    if (response.statusCode != 200) {
      throw StateError(
        'The gateway refused to revoke the class authorisation.',
      );
    }
  }
}

Object? _jsonOrNull(String body) {
  try {
    return jsonDecode(body);
  } on FormatException {
    return null;
  }
}

/// The sentence a refusal carries: the `error` of a JSON body, or the body itself, since the
/// gateway writes most refusals as plain text; null when there is none.
String? _whyRefused(String body) {
  final decoded = _jsonOrNull(body);
  if (decoded is Map) return decoded['error'] as String?;
  final said = body.trim();
  return said.isEmpty ? null : said;
}

/// Tells [leftOut] the gateway's note of the stored records a list does not hold, those it
/// could not read (`N records unreadable: ids`).
void _noteLeftOut(http.Response response, ValueChanged<String>? leftOut) {
  final notice = response.headers['x-ai6-unreadable'];
  if (notice != null && notice.isNotEmpty) leftOut?.call('Left out: $notice');
}
