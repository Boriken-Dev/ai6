// Agents, models, scorecards, clearance and the roles an Agent has.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

extension MissionBoardBoardAgents on MissionBoard {
  /// Operations whose Agents and records this account may read (`agent.read`).
  List<String> get agentOperations => _operationsWith('agent.read');

  /// The models each account and route may use, as the Stations found them (`roster.read`).
  Future<List<DiscoveredModels>> loadModels() async {
    if (demo) {
      return const [
        DiscoveredModels(
          station: 'preview',
          source: 'team/alpha',
          handler: 'claude',
          options: StartOptionsReport(
            models: StartAnswer.known([
              DiscoveredModel(id: 'opus', efforts: ['low', 'high']),
              DiscoveredModel(id: 'haiku'),
            ]),
            efforts: StartAnswer.known([
              DiscoveredChoice(id: 'low'),
              DiscoveredChoice(id: 'high'),
            ]),
            modes: StartAnswer.known([
              DiscoveredChoice(id: 'manual'),
              DiscoveredChoice(id: 'plan'),
            ]),
            config: StartAnswer.notSupported(),
            sessions: StartAnswer.notSupported(),
          ),
        ),
      ];
    }
    final response = await _userRequest('GET', '/v1/user/models');
    if (response.statusCode != 200) {
      throw _readRefused(response.statusCode, 'the models');
    }
    return [
      for (final found in jsonDecode(response.body) as List<dynamic>)
        DiscoveredModels.fromJson(found as Map<String, dynamic>),
    ];
  }

  /// How each Agent, route and model has run an Operation's Missions over its window.
  Future<ScorecardSummary> loadScorecard(String operationId) async {
    if (demo) {
      return ScorecardSummary.fromJson({
        'window_days': 30,
        'small_sample': 5,
        'agents': [
          {
            'agent': '007',
            'standing': {
              'judged': 13,
              'failure_rate': 0.15,
              'small_sample': false,
              'history': {
                'done': [
                  {'mission_id': 'mission-007', 'run_id': 'mission-007.1'},
                ],
              },
              'usage': {'input': 1200, 'output': 300, 'cost_micro_usd': 40000},
              'wall_secs': 1800,
            },
            'routes': [],
          },
        ],
        'models': [],
      });
    }
    final response = await _userRequest(
      'GET',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}/agents/scorecard',
    );
    if (response.statusCode != 200) {
      throw _readRefused(response.statusCode, "the Operation's scorecard");
    }
    return ScorecardSummary.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  /// Holds an Agent at `clearance` or below in an Operation (`agent.configure`).
  Future<void> lowerClearance(
    String operationId,
    String agent,
    String clearance,
    String reason,
  ) async {
    if (demo) throw StateError('Clearance changes are unavailable in preview.');
    final response = await _userRequest(
      'PUT',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}/agents/${Uri.encodeComponent(agent)}/clearance',
      body: {'clearance': clearance, 'reason': reason},
    );
    if (response.statusCode != 200) {
      throw StateError('The gateway refused to lower the clearance.');
    }
  }

  /// Lifts a hold on an Agent, or on the route it names (`agent.configure`).
  Future<void> liftHold(
    String operationId,
    String agent,
    HoldSummary hold,
  ) async {
    if (demo) throw StateError('Holds are unavailable in preview.');
    final query = hold.wholeAgent
        ? ''
        : '?${Uri(queryParameters: {'handler': hold.handler!, 'model': ?hold.model, 'pool': ?hold.pool}).query}';
    final response = await _userRequest(
      'DELETE',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}/agents/${Uri.encodeComponent(agent)}/hold$query',
    );
    if (response.statusCode != 200) {
      throw StateError('The gateway refused to lift the hold.');
    }
  }

  /// Removes an Agent's clearance grant in an Operation (`agent.configure`).
  Future<void> revokeClearanceGrant(String operationId, String agent) async {
    if (demo) throw StateError('Clearance changes are unavailable in preview.');
    final response = await _userRequest(
      'DELETE',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}/agents/${Uri.encodeComponent(agent)}/clearance',
    );
    if (response.statusCode != 200) {
      throw StateError('The gateway refused to remove the clearance grant.');
    }
  }

  List<String> _operationsWith(String action) {
    if (demo) return const ['G'];
    return (userSession?.operations
              .where((operation) => operation.actions.contains(action))
              .map((operation) => operation.operationId)
              .toList() ??
          <String>[])
      ..sort();
  }

  Future<List<AgentRoleSummary>> loadAgentRoles(String operationId) async {
    if (demo) {
      return const [
        AgentRoleSummary(
          id: 'case-officer',
          purpose: 'Coordinate routine Mission work.',
          policy: 'Follow the Operation policy.',
          operationOverride: false,
        ),
      ];
    }
    final token = accessToken;
    if (token == null) throw StateError('Sign in before managing Agent roles.');
    final response = await _client.get(
      apiOrigin.resolve('/v1/user/operations/$operationId/agent-roles'),
      headers: {'authorization': 'Bearer $token'},
    );
    if (response.statusCode != 200) {
      throw StateError('The gateway refused Agent role settings.');
    }
    return (jsonDecode(response.body) as List<dynamic>)
        .map((role) => AgentRoleSummary.fromJson(role as Map<String, dynamic>))
        .toList(growable: false);
  }

  Future<void> saveAgentRole(String operationId, AgentRoleSummary role) async {
    if (demo) {
      throw StateError('Agent role changes are unavailable in preview.');
    }
    final token = accessToken;
    if (token == null) throw StateError('Sign in before managing Agent roles.');
    final response = await _client.put(
      apiOrigin.resolve(
        '/v1/user/operations/$operationId/agent-roles/${role.id}',
      ),
      headers: {
        'authorization': 'Bearer $token',
        'content-type': 'application/json',
      },
      body: jsonEncode(role.toJson()),
    );
    if (response.statusCode != 204) {
      throw StateError('The gateway refused the Agent role update.');
    }
  }

  Future<void> deleteAgentRole(String operationId, String roleId) async {
    if (demo) {
      throw StateError('Agent role changes are unavailable in preview.');
    }
    final token = accessToken;
    if (token == null) throw StateError('Sign in before managing Agent roles.');
    final response = await _client.delete(
      apiOrigin.resolve('/v1/user/operations/$operationId/agent-roles/$roleId'),
      headers: {'authorization': 'Bearer $token'},
    );
    if (response.statusCode != 204) {
      throw StateError('The gateway refused the Agent role removal.');
    }
  }
}
