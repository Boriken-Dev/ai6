// Finding, creating, renaming, deleting and judging Missions and their Runs, and the proposals to start one.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

extension MissionBoardBoardMissions on MissionBoard {
  List<String> get proposalOperations => demo
      ? const ['G']
      : userSession?.operations
                .where((operation) => canCreateMission(operation.operationId))
                .map((operation) => operation.operationId)
                .toList(growable: false) ??
            const [];

  Future<void> decideMissionProposal({
    required String operationId,
    required String proposalId,
    required bool approve,
  }) async {
    if (demo) {
      throw StateError('Proposal decisions are unavailable in preview.');
    }
    if (!canCreateMission(operationId)) {
      throw StateError(
        'This account cannot authorize Missions in this Operation.',
      );
    }
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before deciding on a Mission proposal.');
    }
    final action = approve ? 'approve' : 'reject';
    final response = await _client.post(
      apiOrigin.resolve(
        '/v1/user/operations/${Uri.encodeComponent(operationId)}'
        '/mission-proposals/${Uri.encodeComponent(proposalId)}/$action',
      ),
      headers: {'authorization': 'Bearer $token'},
    );
    if (response.statusCode != (approve ? 202 : 200)) {
      throw StateError('The gateway refused the Mission proposal decision.');
    }
    await refresh();
  }

  /// The UID of the Mission [id] names, in [operationId] when one is given: its UID, or any
  /// handle it had, as Universal Exports looks it up; `null` when it names none this person
  /// may read.
  Future<String?> resolveMission(String? operationId, String id) async {
    if (demo || accessToken == null) return null;
    final response = await _core(
      '/v1/missions?mission=${Uri.encodeQueryComponent(id)}'
      '${operationId == null ? '' : '&operation=${Uri.encodeQueryComponent(operationId)}'}',
    );
    if (response?.statusCode != 200) return null;
    final found = (jsonDecode(response!.body) as List<dynamic>)
        .cast<Map<String, dynamic>>();
    if (found.length != 1) return null;
    final mission = found.single;
    if (mission['handle'] case final String handle) {
      missionHandles = {
        ...missionHandles,
        (mission['operation_id'] as String, mission['mission_id'] as String):
            handle,
      };
    }
    return mission['mission_id'] as String;
  }

  /// Searches the Registry's briefs and outcomes in Universal Exports.
  Future<({List<Map<String, dynamic>> missions, bool more})> searchMissions(
    Map<String, String> filters,
  ) async {
    final query = Uri(queryParameters: filters).query;
    final response = await _core('/v1/missions/search?$query');
    if (response?.statusCode != 200) {
      throw GatewayRefused(response?.statusCode ?? 0, 'Mission search failed.');
    }
    final page = jsonDecode(response!.body) as Map<String, dynamic>;
    return (
      missions: (page['missions'] as List<dynamic>)
          .cast<Map<String, dynamic>>(),
      more: page['more'] as bool,
    );
  }

  /// The Mission [id] names by UID or handle, read from the Registry when the board does not hold it.
  Future<MissionGroup?> findMission(String operationId, String id) async {
    if (demo || accessToken == null) return null;
    final response = await _core(
      '/v1/operations/${Uri.encodeComponent(operationId)}'
      '/missions/${Uri.encodeComponent(id)}',
    );
    if (response?.statusCode == 404) return null;
    if (response?.statusCode != 200) {
      throw GatewayRefused(
        response?.statusCode ?? 0,
        'The Mission could not be read.',
      );
    }
    final mission = WireBoardMission.fromJson(
      jsonDecode(response!.body) as Map<String, dynamic>,
    );
    return MissionGroup(
      operationId: mission.operationId,
      missionId: mission.missionId,
      runs: mission.runs.map(RunSummary.fromWire).toList(growable: false),
      pending: switch (mission.pending) {
        final pending? => PendingMission.fromWire(pending),
        _ => null,
      },
      disposition: switch (mission.disposition) {
        final disposition? => MissionDisposition.fromWire(disposition),
        _ => null,
      },
      wait: switch (mission.wait) {
        final wait? => MissionWait.fromWire(wait),
        _ => null,
      },
      registryHandle: mission.handle ?? mission.missionId,
      registryHistory: mission.history
          .map(MissionRunSummary.fromWire)
          .toList(growable: false),
    );
  }

  /// Reads a Run that is absent from the board.
  Future<RunSummary?> findRun(String id) async {
    if (demo || accessToken == null) return null;
    final response = await _core('/v1/runs/${Uri.encodeComponent(id)}');
    if (response?.statusCode == 404) return null;
    if (response?.statusCode != 200) {
      throw GatewayRefused(
        response?.statusCode ?? 0,
        'The Run could not be read.',
      );
    }
    return RunSummary.fromJson(
      jsonDecode(response!.body) as Map<String, dynamic>,
    );
  }

  /// The Mission's `revision` from its own route: what a delete names to be refused when the
  /// Mission has changed since the person saw it. `null` when the gateway names none.
  Future<int?> missionRevision(String operationId, String missionId) async {
    if (demo) return null;
    final response = await _userRequest(
      'GET',
      '/v1/operations/${Uri.encodeComponent(operationId)}'
          '/missions/${Uri.encodeComponent(missionId)}',
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the Mission (HTTP ${response.statusCode}).',
      );
    }
    return WireBoardMission.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    ).revision;
  }

  /// Deletes the settled Mission [missionId] of [operationId] with everything kept by it, and
  /// reads the board again. A refusal (a Mission that is not settled, a person without
  /// `mission.delete`) is a [GatewayRefused] in Universal Exports' own words.
  ///
  /// [ifRevision] is the Mission's `revision` as the person saw it; the gateway refuses the
  /// delete when the Mission has moved on since.
  Future<void> deleteMission({
    required String operationId,
    required String missionId,
    int? ifRevision,
  }) async {
    if (demo) throw StateError('Deleting a Mission is unavailable in preview.');
    final response = await _userRequest(
      'DELETE',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}'
          '/missions/${Uri.encodeComponent(missionId)}'
          '${ifRevision == null ? '' : '?if_revision=$ifRevision'}',
    );
    _requireDeleted(response, 'delete the Mission');
    missionHandles = {
      for (final entry in missionHandles.entries)
        if (entry.key != (operationId, missionId)) entry.key: entry.value,
    };
    missionRuns = {
      for (final entry in missionRuns.entries)
        if (entry.key != (operationId, missionId)) entry.key: entry.value,
    };
    notifyListeners();
    await refresh();
  }

  /// Deletes the ended Run [runId] (AI6's ID) of [operationId] with its final report and context;
  /// its Mission stays. Refusals are as for [deleteMission].
  Future<void> deleteRun({
    required String operationId,
    required String missionId,
    required String runId,
  }) async {
    if (demo) throw StateError('Deleting a Run is unavailable in preview.');
    final response = await _userRequest(
      'DELETE',
      '/v1/user/runs/${Uri.encodeComponent(runId)}',
    );
    _requireDeleted(response, 'delete the Run');
    final key = (operationId, missionId);
    if (missionRuns[key] case final runs?) {
      missionRuns = {
        ...missionRuns,
        key: [
          for (final run in runs)
            if (run.runId != runId) run,
        ],
      };
    }
    notifyListeners();
    await refresh();
  }

  void _requireDeleted(http.Response response, String what) {
    if (response.statusCode == 200) return;
    String? words;
    try {
      words =
          (jsonDecode(response.body) as Map<String, dynamic>)['error']
              as String?;
    } on Object {
      words = null;
    }
    throw GatewayRefused(
      response.statusCode,
      words ?? 'The gateway refused to $what (HTTP ${response.statusCode}).',
    );
  }

  /// Gives a Mission the handle [handle]; its UID, and every route to it, stays. A refusal is
  /// a [GatewayRefused] in Universal Exports' own words.
  Future<String> renameMission({
    required String operationId,
    required String missionId,
    required String handle,
  }) async {
    if (demo) throw StateError('Renaming a Mission is unavailable in preview.');
    final response = await _userRequest(
      'POST',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}'
          '/missions/${Uri.encodeComponent(missionId)}/rename',
      body: {'handle': handle},
    );
    if (response.statusCode != 200) {
      String? words;
      try {
        words =
            (jsonDecode(response.body) as Map<String, dynamic>)['error']
                as String?;
      } on Object {
        words = null;
      }
      throw GatewayRefused(
        response.statusCode,
        words ??
            'The gateway refused the rename (HTTP ${response.statusCode}).',
      );
    }
    final renamed = jsonDecode(response.body) as Map<String, dynamic>;
    final now = renamed['handle'] as String;
    missionHandles = {...missionHandles, (operationId, missionId): now};
    notifyListeners();
    return now;
  }

  /// The latest run at a Mission with its final report, which only the Mission's own detail
  /// carries; `null` before one is recorded and in preview.
  Future<MissionRunSummary?> loadLatestRun(
    String operationId,
    String missionId,
  ) async {
    if (demo) return currentRun(operationId, missionId);
    final response = await _userRequest(
      'GET',
      '/v1/operations/${Uri.encodeComponent(operationId)}'
          '/missions/${Uri.encodeComponent(missionId)}',
    );
    if (response.statusCode == 404) return null;
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        'The gateway refused the Mission.',
      );
    }
    final mission = WireBoardMission.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
    return mission.history
        .map(MissionRunSummary.fromWire)
        .fold<MissionRunSummary?>(
          null,
          (latest, attempt) => latest == null || attempt.number > latest.number
              ? attempt
              : latest,
        );
  }

  /// Says what the person found when they checked a Mission's outcome: `confirmed`, `disputed`
  /// or `failed-verification`.
  Future<void> giveVerdict({
    required String operationId,
    required String missionId,
    required String verdict,
    String? note,
  }) async {
    if (demo) throw StateError('A verdict is unavailable in preview.');
    final response = await _userRequest(
      'POST',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}'
          '/missions/${Uri.encodeComponent(missionId)}/verdict',
      body: {'verdict': verdict, 'note': ?note},
    );
    if (response.statusCode != 200) {
      String? words;
      try {
        words =
            (jsonDecode(response.body) as Map<String, dynamic>)['error']
                as String?;
      } on Object {
        words = null;
      }
      throw GatewayRefused(
        response.statusCode,
        words ??
            'The gateway refused the verdict (HTTP ${response.statusCode}).',
      );
    }
    await refresh();
  }

  /// Asks the Station to probe a verifying Mission's deliverables; the findings arrive on the
  /// run's evidence once it has run them.
  Future<void> probeMission({
    required String operationId,
    required String missionId,
  }) async {
    if (demo) throw StateError('A probe is unavailable in preview.');
    final response = await _userRequest(
      'POST',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}'
          '/missions/${Uri.encodeComponent(missionId)}/probe',
      body: const <String, Object?>{},
    );
    _requireOk(response, 'the probe');
  }

  /// Decides a verifying Mission: `done`, `redispatch` (with an optional [amendment] for the
  /// next run) or `failed`, each with its [reason]. A `done` over deliverables the Station does not
  /// find is refused, naming each, unless [overrideDeliverables] gives the reason to pass over
  /// them. Returns the decision as recorded, with the run it is on.
  Future<Map<String, dynamic>> verifyMission({
    required String operationId,
    required String missionId,
    required String decision,
    required String reason,
    String? amendment,
    String? overrideDeliverables,
  }) async {
    if (demo) throw StateError('A decision is unavailable in preview.');
    final response = await _userRequest(
      'POST',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}'
          '/missions/${Uri.encodeComponent(missionId)}/verify',
      body: {
        'decision': decision,
        'reason': reason,
        'amendment': ?amendment,
        'override_deliverables': ?overrideDeliverables,
      },
    );
    _requireOk(response, 'the decision');
    await refresh();
    return jsonDecode(response.body) as Map<String, dynamic>;
  }

  /// The Mission's state on the board now, or `null` when the board does not list it.
  String? missionState(String operationId, String missionId) {
    for (final mission in missionGroups()) {
      if (mission.operationId == operationId &&
          mission.missionId == missionId) {
        return mission.state;
      }
    }
    return null;
  }

  /// Throws the gateway's own words when [response] is not a 200.
  void _requireOk(http.Response response, String what) {
    if (response.statusCode == 200) return;
    String? words;
    try {
      words =
          (jsonDecode(response.body) as Map<String, dynamic>)['error']
              as String?;
    } on Object {
      words = null;
    }
    throw GatewayRefused(
      response.statusCode,
      words ?? 'The gateway refused $what (HTTP ${response.statusCode}).',
    );
  }

  /// The latest run at a Mission, whose Run sets its state; `null` before one is
  /// recorded.
  MissionRunSummary? currentRun(String operationId, String missionId) =>
      history(operationId, missionId).fold<MissionRunSummary?>(
        null,
        (latest, attempt) =>
            latest == null || attempt.number > latest.number ? attempt : latest,
      );

  MissionBriefSummary? missionBrief(String operationId, String missionId) =>
      missionBriefs
          .where(
            (mission) =>
                mission.operationId == operationId &&
                mission.missionId == missionId,
          )
          .firstOrNull;

  /// Queues a Mission of [operationId] from a brief, as the person writes it; answers its ID.
  /// The gateway answers `202`, and the board is read again so the Mission shows.
  Future<String> createMission({
    required String operationId,
    required String title,
    required String prompt,
  }) async {
    if (demo) {
      throw StateError('Mission creation is unavailable in preview mode.');
    }
    final token = accessToken;
    if (token == null) throw StateError('Sign in before creating a Mission.');
    final response = await _client.post(
      apiOrigin.resolve(
        '/v1/user/operations/${Uri.encodeComponent(operationId)}/missions',
      ),
      headers: {
        'authorization': 'Bearer $token',
        'content-type': 'application/json',
      },
      body: jsonEncode({'title': title, 'prompt': prompt}),
    );
    if (response.statusCode != 202) {
      throw StateError('The gateway refused the Mission brief.');
    }
    final body = jsonDecode(response.body) as Map<String, dynamic>;
    await refresh();
    return body['mission_id'] as String;
  }
}
