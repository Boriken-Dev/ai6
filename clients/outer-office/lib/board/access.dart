// What the signed-in person may do on the board, and the controls they request.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

extension MissionBoardBoardAccess on MissionBoard {
  bool canReadMissions(String operationId) =>
      userSession?.operations.any(
        (operation) =>
            operation.operationId == operationId &&
            operation.actions.contains('mission.read'),
      ) ??
      false;

  /// Operations of the Station board whose Missions this account may read, so a
  /// placement preview can be asked for them.
  List<String> get previewOperations =>
      (stationBoard.stations.expand((station) => station.operations).toSet()
            ..removeWhere((operation) => !canReadMissions(operation)))
          .toList()
        ..sort();

  Future<PlacementPreview> loadPlacementPreview(String operationId) async {
    if (demo) {
      return const PlacementPreview(
        operationId: 'G',
        policyStation: 'station-control-01',
        choices: [
          PlacementChoice(
            station: 'station-control-01',
            theater: 'local',
            agent: '007',
            mode: 'field',
            score: 1.03,
          ),
        ],
        rejections: [
          PlacementRejection(
            station: 'station-remote-02',
            reason: 'it has not checked in for 120 seconds (gone dark)',
          ),
        ],
      );
    }
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before previewing placement.');
    }
    final response = await _client.get(
      apiOrigin.resolve(
        '/v1/user/operations/${Uri.encodeComponent(operationId)}/placement-preview',
      ),
      headers: {'authorization': 'Bearer $token'},
    );
    if (response.statusCode == 403) throw const PlacementForbidden();
    if (response.statusCode != 200) {
      throw StateError('The gateway refused the placement preview.');
    }
    return PlacementPreview.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  /// Whether this account holds [action] on the Operation.
  bool hasOperationAction(String operationId, String action) =>
      userSession?.operations.any(
        (operation) =>
            operation.operationId == operationId &&
            operation.actions.contains(action),
      ) ??
      false;

  /// How long ago a Unix time was, in words.
  String describeAge(double at) {
    final seconds = (DateTime.now().millisecondsSinceEpoch / 1000 - at).round();
    if (seconds < 90) return 'just now';
    if (seconds < 5400) return '${(seconds / 60).round()} minutes ago';
    if (seconds < 129600) return '${(seconds / 3600).round()} hours ago';
    return '${(seconds / 86400).round()} days ago';
  }

  bool canCreateMission(String operationId) =>
      userSession?.operations.any(
        (operation) =>
            operation.operationId == operationId &&
            operation.actions.contains('mission.create'),
      ) ??
      false;

  bool canControlMission(String operationId) =>
      userSession?.operations.any(
        (operation) =>
            operation.operationId == operationId &&
            operation.actions.contains('mission.control'),
      ) ??
      false;

  /// Whether this person may delete settled Missions of [operationId] (`mission.delete`).
  bool canDeleteMission(String operationId) =>
      userSession?.operations.any(
        (operation) =>
            operation.operationId == operationId &&
            operation.actions.contains('mission.delete'),
      ) ??
      false;

  /// Whether this person may delete ended Runs of [operationId] (`run.delete`).
  bool canDeleteRun(String operationId) =>
      userSession?.operations.any(
        (operation) =>
            operation.operationId == operationId &&
            operation.actions.contains('run.delete'),
      ) ??
      false;

  /// Keeps [status] as the latest control of its Mission and moves the Mission's request to
  /// where it stands: accepted while open, applied or refused once the Station answered, and
  /// with [ended], outcome unknown when it is still open.
  void _recordControl(
    ControlStatusSummary status,
    String action, {
    bool ended = false,
  }) {
    controls = Map.unmodifiable({
      ...controls,
      (status.operationId, status.missionId): status,
    });
    final stage = switch (status.status) {
      'applied' => ControlStage.applied,
      'rejected' ||
      'expired_undelivered' ||
      'expired_unanswered' => ControlStage.refused,
      _ => ended ? ControlStage.unknown : ControlStage.accepted,
    };
    requests = Map.unmodifiable({
      ...requests,
      (status.operationId, status.missionId): PendingControl(
        operationId: status.operationId,
        missionId: status.missionId,
        action: action,
        stage: stage,
        controlId: status.controlId,
        stationId: status.stationId,
      ),
    });
    notifyListeners();
  }

  /// Asks the Station holding a Mission to cancel, retry, resume or interrupt it, and
  /// follows the control for up to [wait] until the Station reports its outcome. The request
  /// is open (sending, accepted, then outcome unknown if the wait ends first) until the
  /// Station applies or refuses it; [checkControl] reads it again without asking twice.
  Future<ControlStatusSummary> requestControl({
    required String operationId,
    required String missionId,
    required String action,
    String? agent,
    String? message,
    String? runId,
    Duration? wait,
    Duration? pollEvery,
  }) async {
    if (demo) {
      throw StateError('Mission controls are unavailable in preview.');
    }
    // A retake is a new run of the Mission's item, so it takes `mission.create`.
    if (!(action == 'retake'
        ? canCreateMission(operationId)
        : canControlMission(operationId))) {
      throw StateError(
        'This account cannot control Missions in this Operation.',
      );
    }
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before controlling a Mission.');
    }
    if (requestInProgress(operationId, missionId)) {
      throw StateError('A request is in progress for this Mission.');
    }
    final path =
        '/v1/user/operations/${Uri.encodeComponent(operationId)}'
        '/missions/${Uri.encodeComponent(missionId)}/actions';
    _request(
      PendingControl(
        operationId: operationId,
        missionId: missionId,
        action: action,
        stage: ControlStage.sending,
      ),
    );
    void dropRequest() {
      requests = Map.unmodifiable(
        {...requests}..remove((operationId, missionId)),
      );
      notifyListeners();
    }

    final http.Response response;
    try {
      response = await _client.post(
        apiOrigin.resolve(path),
        headers: {
          'authorization': 'Bearer $token',
          'content-type': 'application/json',
        },
        body: jsonEncode({
          'action': action,
          'idempotency_key':
              'oo-${DateTime.now().microsecondsSinceEpoch}-${_controlSerial++}',
          'agent': ?agent,
          'message': ?message,
          'run_id': ?runId,
        }),
      );
    } on Object {
      dropRequest();
      rethrow;
    }
    if (response.statusCode != 202 && response.statusCode != 200) {
      dropRequest();
      throw StateError(switch (response.statusCode) {
        403 => 'This account cannot control Missions in this Operation.',
        404 =>
          'Universal Exports does not know this Mission in this Operation.',
        409 => _conflictText(response.body),
        503 => 'No Station can take the control now; try again shortly.',
        _ => 'The gateway refused the control.',
      });
    }
    var status = ControlStatusSummary.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
    if (!_takes(token)) return status;
    _recordControl(status, action);
    // The wait counts the pauses, not the clock, so a long wait is the same everywhere.
    var waited = Duration.zero;
    final limit = wait ?? limits.controls.wait;
    final pause = pollEvery ?? limits.controls.poll;
    while (status.isOpen && waited < limit) {
      await Future<void>.delayed(pause);
      waited += pause;
      if (!_takes(token)) return status;
      final polled = await _client.get(
        apiOrigin.resolve('$path/${Uri.encodeComponent(status.controlId)}'),
        headers: {'authorization': 'Bearer $token'},
      );
      if (polled.statusCode != 200) break;
      status = ControlStatusSummary.fromJson(
        jsonDecode(polled.body) as Map<String, dynamic>,
      );
      if (!_takes(token)) return status;
      _recordControl(status, action);
    }
    if (!_takes(token)) return status;
    _recordControl(status, action, ended: true);
    await refresh();
    return status;
  }

  /// Reads the control a Mission's open request names once more, never asking again.
  Future<ControlStatusSummary?> checkControl(
    String operationId,
    String missionId,
  ) async {
    final request = requests[(operationId, missionId)];
    final controlId = request?.controlId;
    final token = accessToken;
    if (request == null || controlId == null || token == null || demo) {
      return null;
    }
    final polled = await _client.get(
      apiOrigin.resolve(
        '/v1/user/operations/${Uri.encodeComponent(operationId)}'
        '/missions/${Uri.encodeComponent(missionId)}/actions/'
        '${Uri.encodeComponent(controlId)}',
      ),
      headers: {'authorization': 'Bearer $token'},
    );
    if (polled.statusCode != 200 || !_takes(token)) return null;
    final status = ControlStatusSummary.fromJson(
      jsonDecode(polled.body) as Map<String, dynamic>,
    );
    _recordControl(status, request.action, ended: true);
    return status;
  }

  /// Whether the person may see any charge: M's (`config.read` on charges), an Operation's
  /// (`mission.read`) or a Station's (`station.read`), or may converse with one.
  bool get canOpenCharges =>
      demo ||
      (userSession?.config['charges']?.contains('config.read') ?? false) ||
      (userSession?.operations.any(
            (operation) =>
                operation.actions.contains('mission.read') ||
                operation.actions.contains('charge.converse'),
          ) ??
          false) ||
      (userSession?.stations.any(
            (station) =>
                station.actions.contains('station.read') ||
                station.actions.contains('charge.converse'),
          ) ??
          false);

  /// Whether Moneypenny is on this deployment, once the profile has said so.
  bool get moneypennyServed => demo || (userSession?.moneypenny ?? false);

  /// Whether `GET /v1/user/assistant/agent-links` answered 403 for this sign-in.
  bool get agentLinksForbidden => !demo && _agentLinksForbidden;

  /// Whether the person may read the roster every Station reads.
  bool get canReadRoster =>
      demo || (userSession?.roster.contains('roster.read') ?? false);

  /// Whether the person may edit it.
  bool get canManageRoster =>
      demo || (userSession?.roster.contains('roster.manage') ?? false);

  /// Whether the person may list the records of the roster route kind [kind]: a configuration
  /// family (`charges`) by `config.read` on it, any other kind by `roster.read`.
  bool canReadRecords(String kind) =>
      Vocabularies.current.configRecordKinds.contains(kind)
      ? demo || (userSession?.config[kind]?.contains('config.read') ?? false)
      : canReadRoster;

  /// Whether the person may edit the records of [kind].
  bool canManageRecords(String kind) =>
      Vocabularies.current.configRecordKinds.contains(kind)
      ? demo || (userSession?.config[kind]?.contains('config.manage') ?? false)
      : canManageRoster;

  /// Whether the person may approve a provider library a Station found: the `plugin.manage`
  /// action, which only the chief holds until a role is given it.
  bool get canManagePlugins => !demo && globalActions.contains('plugin.manage');

  /// Whether the person may list any record the Roster page shows.
  bool get canReadAnyRecords =>
      canReadRoster ||
      Vocabularies.current.configRecordKinds.words.any(canReadRecords);

  /// The person's actions on the global access policy and the accounts (`access.read`,
  /// `access.manage`, `account.manage`).
  List<String> get globalActions => userSession?.globalActions ?? const [];

  /// Operations whose own access policy this account may read (`access.read`).
  List<String> get accessOperations => _operationsWith('access.read');

  /// Whether the Access page has anything to show this person: the global policy, the
  /// accounts, or an Operation's own policy.
  bool get canOpenAccess =>
      globalActions.contains('access.read') ||
      globalActions.contains('account.manage') ||
      (userSession?.operations.any(
            (operation) => operation.actions.contains('access.read'),
          ) ??
          false);

  /// Whether the Compartments page has anything to show this person: they manage compartments,
  /// may consent to a cover, or are read into one.
  bool get canOpenCompartments =>
      globalActions.contains('compartment.manage') ||
      (userSession?.operations.any(
            (operation) =>
                operation.actions.contains('compartment.cover') ||
                operation.compartments.isNotEmpty,
          ) ??
          false);

  /// Whether this account may read an Operation's scorecard: `agent.read` there and
  /// `roster.read`, since it shows which model each Agent ran on.
  bool canReadScorecard(String operationId) =>
      canReadRoster && agentOperations.contains(operationId);

  /// Whether this account may approve, reject, rework, or talk over step requests in [operationId].
  bool canDecideGreenInk(String operationId) =>
      demo || greenInkOperations.contains(operationId);

  /// Whether this account may answer `ask_person` questions in [operationId].
  bool canAnswerGreenInkQuestions(String operationId) =>
      demo || greenInkQuestionOperations.contains(operationId);

  bool get canReadAudit =>
      (userSession?.operations.any(
            (operation) => operation.actions.contains('audit.read'),
          ) ??
          false) ||
      (userSession?.stations.any(
            (station) => station.actions.contains('audit.read'),
          ) ??
          false);

  List<String> get readableStations =>
      userSession?.stations
          .where((station) => station.actions.contains('station.read'))
          .map((station) => station.stationId)
          .toList(growable: false) ??
      const [];

  /// Whether this account may read [station]'s settings, which the Stations page links to.
  bool readsSettings(StationSummary station) =>
      !demo && readableStations.contains(station.stationId);

  bool canConfigureStation(String stationId) =>
      userSession?.stations.any(
        (station) =>
            station.stationId == stationId &&
            station.actions.contains('station.configure'),
      ) ??
      false;

  bool canEnrollStation(String stationId) =>
      userSession?.stations.any(
        (station) =>
            station.stationId == stationId &&
            station.actions.contains('station.enroll'),
      ) ??
      false;

  bool canHostStation(String stationId) =>
      userSession?.stations.any(
        (station) =>
            station.stationId == stationId &&
            station.actions.contains('station.host'),
      ) ??
      false;

  bool canDecideRepairOn(String stationId) =>
      userSession?.stations.any(
        (station) =>
            station.stationId == stationId &&
            station.actions.contains('approval.decide'),
      ) ??
      false;

  bool canReadAgentRoles(String operationId) =>
      userSession?.operations.any(
        (operation) =>
            operation.operationId == operationId &&
            operation.actions.contains('agent.read'),
      ) ??
      false;

  bool canConfigureAgentRoles(String operationId) =>
      userSession?.operations.any(
        (operation) =>
            operation.operationId == operationId &&
            operation.actions.contains('agent.configure'),
      ) ??
      false;
}
