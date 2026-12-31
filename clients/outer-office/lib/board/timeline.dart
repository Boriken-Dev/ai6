// The timeline, sleepers and account pools.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

extension MissionBoardBoardTimeline on MissionBoard {
  /// Operations whose activity timeline this account may read (`audit.read`).
  List<String> get timelineOperations =>
      (userSession?.operations
                .where((operation) => operation.actions.contains('audit.read'))
                .map((operation) => operation.operationId)
                .toList() ??
            <String>[])
        ..sort();

  /// One page of an Operation's activity timeline, newest first.
  Future<TimelinePageSummary> loadTimeline({
    required String operationId,
    String? missionId,
    String? cursor,
    int? limit,
  }) async {
    if (demo) {
      return TimelinePageSummary(
        items:
            [
                  TimelineItemSummary(
                    id: 'event:preview-2',
                    at: _demoNow() - 90,
                    kind: 'control',
                    action: 'resume.applied',
                    operationId: operationId,
                    stationId: 'station-control-01',
                    missionId: 'mission-007',
                    actor: 'operator-007',
                    detail: const {'state': 'working'},
                  ),
                  TimelineItemSummary(
                    id: 'event:preview-1',
                    at: _demoNow() - 150,
                    kind: 'lifecycle',
                    action: 'blocked',
                    operationId: operationId,
                    stationId: 'station-control-01',
                    missionId: 'mission-007',
                    runId: 'preview-run-007',
                  ),
                ]
                .where(
                  (item) => missionId == null || item.missionId == missionId,
                )
                .toList(growable: false),
      );
    }
    final token = accessToken;
    if (token == null) throw StateError('Sign in before viewing the timeline.');
    final http.Response response;
    try {
      response = await _client.get(
        apiOrigin
            .resolve(
              '/v1/user/operations/${Uri.encodeComponent(operationId)}/timeline',
            )
            .replace(
              queryParameters: {
                'limit': '${limit ?? limits.pages.timeline}',
                'mission': ?missionId,
                'cursor': ?cursor,
              },
            ),
        headers: {'authorization': 'Bearer $token'},
      );
    } on Object {
      _failed(BoardSource.timeline);
      rethrow;
    }
    if (response.statusCode != 200) {
      _failed(BoardSource.timeline, forbidden: response.statusCode == 403);
      throw _readRefused(response.statusCode, 'the Operation timeline');
    }
    _live(BoardSource.timeline);
    return TimelinePageSummary.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  /// Operations whose Sleepers this account may read (`mission.read`).
  List<String> get sleeperOperations => _operationsWith('mission.read');

  /// Operations whose Sleepers this account may authorize, revoke, stop and run (`mission.control`).
  List<String> get sleeperControlOperations =>
      _operationsWith('mission.control');

  /// Sends a verb (`authorize`, `revoke`, `disable`, `enable`, `renew` or `fire`) for a
  /// Sleeper and returns what to tell the person. A refusal throws [GatewayRefused] with the gateway's
  /// own words.
  Future<String> sleeperVerb(
    String operationId,
    String name,
    String verb, {
    bool supersede = false,
  }) async {
    if (demo) return 'Preview: nothing was changed.';
    final response = await _userRequest(
      'POST',
      '/v1/user/operations/${Uri.encodeComponent(operationId)}'
          '/sleepers/${Uri.encodeComponent(name)}/$verb',
      body: verb == 'fire' ? {'supersede': supersede} : null,
    );
    if (response.statusCode != 200 && response.statusCode != 202) {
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
            'The gateway refused to $verb $name (HTTP ${response.statusCode}).',
      );
    }
    final answer = jsonDecode(response.body) as Map<String, dynamic>;
    return switch (answer['state']) {
      'fired' => 'Queued $name now as window ${answer['window']}.',
      'waiting' =>
        'Superseding the Run in flight; $name runs as window '
            '${answer['window']} once it is out of the way.',
      'renewed' =>
        '$name has a new standing Mission; the next window due starts it.',
      final String state => '$name is $state.',
      _ => 'Done.',
    };
  }

  /// Operations whose account pools this account may read (`pool.read`).
  List<String> get poolOperations => _operationsWith('pool.read');

  /// Operations whose pool accounts' logins this account may change (`pool.manage`).
  List<String> get poolManageOperations => _operationsWith('pool.manage');

  /// Asks the gateway to change an account's login in [operationId]; returns what to tell the
  /// person. Only the status of a refusal is reported, never a body.
  Future<String> changePoolLogin(
    String operationId,
    String pool,
    String account,
    PoolLoginChange change,
  ) async {
    if (demo) return 'Preview: no login was changed.';
    final token = accessToken;
    if (token == null) throw StateError('Sign in before changing a login.');
    final login =
        '/v1/user/operations/${Uri.encodeComponent(operationId)}/pools/'
        '${Uri.encodeComponent(pool)}/${Uri.encodeComponent(account)}/login';
    final headers = {'authorization': 'Bearer $token'};
    final http.Response response;
    final String done;
    switch (change) {
      case PoolLoginAddStation(:final station):
        response = await _client.post(
          apiOrigin.resolve('$login/stations'),
          headers: {...headers, 'content-type': 'application/json'},
          body: jsonEncode({'station': station}),
        );
        done =
            'Asked a Station holding the login to seal it to $station at its next check-in.';
      case PoolLoginRemoveStation(:final station):
        response = await _client.delete(
          apiOrigin.resolve('$login/stations/${Uri.encodeComponent(station)}'),
          headers: headers,
        );
        done =
            'Asked a Station holding the login to stop sealing it to $station.';
      case PoolLoginForget(:final signOut):
        response = await _client.delete(
          apiOrigin
              .resolve(login)
              .replace(
                queryParameters: signOut ? const {'sign_out': 'true'} : null,
              ),
          headers: headers,
        );
        done = signOut
            ? 'Asked a Station holding the login to sign it out at the provider and forget it.'
            : 'The login was forgotten.';
    }
    return switch (response.statusCode) {
      200 || 202 || 204 => done,
      403 => 'This account may not change that login (HTTP 403).',
      404 => 'No such account or login (HTTP 404).',
      final status => 'The gateway refused the change (HTTP $status).',
    };
  }

  /// Gives [pool], or its [account], the name [to], or moves the account to [toPool]; returns
  /// what to tell the person, in the gateway's words when it refuses.
  Future<String> renamePool(
    String pool, {
    String? account,
    String? to,
    String? toPool,
  }) async {
    if (demo) return 'Preview: nothing was renamed.';
    final response = await _userRequest(
      'POST',
      '/v1/user/pools/${Uri.encodeComponent(pool)}'
          '${account == null ? '' : '/${Uri.encodeComponent(account)}'}/rename',
      body: account == null ? {'to': to} : {'account': ?to, 'pool': ?toPool},
    );
    if (response.statusCode == 204) {
      return toPool == null ? 'Renamed.' : 'Moved.';
    }
    try {
      if (jsonDecode(utf8.decode(response.bodyBytes)) case {
        'error': final String why,
      }) {
        return why;
      }
    } on FormatException {
      // The status says enough.
    }
    return 'The gateway refused the change (HTTP ${response.statusCode}).';
  }

  /// What this person can sign in to, and the pools they may add an account to (`pool.manage` on
  /// some Operation).
  Future<AccountOffers> loadAccountOffers() async {
    if (demo) return AccountOffers.none;
    final response = await _userRequest('GET', '/v1/user/sign-in/services');
    if (response.statusCode != 200) {
      throw _readRefused(response.statusCode, 'the services to sign in to');
    }
    return AccountOffers.read(response.bodyBytes);
  }

  Future<BrowserStream> _openAccountSignIn() async {
    if (signInSocket case final open?) return open();
    if (await browserLinks.open(signInProtocol, '') case final stream?) {
      return stream;
    }
    final socket = WebSocketChannel.connect(
      socketUri(apiOrigin, '/v1/socket/sign-in'),
    );
    final stream = PlainStream(socket);
    try {
      await socket.ready.timeout(limits.terminal.connectTimeout);
      return stream;
    } on Object {
      unawaited(stream.close());
      rethrow;
    }
  }

  /// Asks the gateway to read an account's usage from its provider now, and says what came of it.
  /// A reading made a moment ago is reused. Only the status of a refusal is reported, never a body.
  Future<String> readPoolUsage(
    String operationId,
    String pool,
    String account,
  ) async {
    if (demo) return 'Preview: no usage was read.';
    final token = accessToken;
    if (token == null) throw StateError('Sign in before reading usage.');
    final response = await _client.post(
      apiOrigin.resolve(
        '/v1/user/operations/${Uri.encodeComponent(operationId)}/pools/'
        '${Uri.encodeComponent(pool)}/${Uri.encodeComponent(account)}/usage',
      ),
      headers: {'authorization': 'Bearer $token'},
    );
    return switch (response.statusCode) {
      200 || 202 => _usageOutcome(response),
      403 => 'This account may not read that usage (HTTP 403).',
      404 => 'No such account (HTTP 404).',
      final status => 'The gateway refused the request (HTTP $status).',
    };
  }

  /// What a Station answered to a request for usage, from the board entry the gateway returned.
  String _usageOutcome(http.Response response) {
    try {
      final read =
          (jsonDecode(response.body) as Map<String, dynamic>)['usage_read'];
      if (read is Map<String, dynamic>) {
        final result = read['result'];
        if (read['answered_at'] != null && result is String) {
          return 'Usage: $result.';
        }
      }
    } on Object {
      // The board shows the request either way.
    }
    return 'Asked a Station holding the account to read its usage; the board shows it when one answers.';
  }

  /// The pool accounts an Operation may draw from.
  Future<List<PoolAccountSummary>> loadPools(String operationId) async {
    if (demo) {
      return [
        PoolAccountSummary(
          pool: 'claude-team',
          account: 'alpha',
          handler: 'claude',
          kind: 'claude-oauth-token',
          active: ['mission-007'],
          maxConcurrent: 2,
          windows: [
            QuotaWindowSummary(name: 'five_hour', usedPermille: 640),
            QuotaWindowSummary(name: 'seven_day', usedPermille: 210),
          ],
          tokensToday: 182_400,
          login: PoolLogin(
            stations: ['station-a', 'station-b'],
            expiresAt: 1_798_172_800,
            renewedAt: 1_797_990_000,
            lastResult: 'renewed',
            lastAttemptAt: 1_797_990_000,
          ),
        ),
        PoolAccountSummary(
          pool: 'claude-team',
          account: 'beta',
          handler: 'claude',
          kind: 'claude-oauth-token',
          active: [],
          windows: [
            QuotaWindowSummary(
              name: 'five_hour',
              usedPermille: 1000,
              status: 'rejected',
            ),
          ],
          limitedUntil: _demoNow() + 10800,
          tokensToday: 951_020,
          login: PoolLogin(
            needsPerson: 'the login was refused as expired',
            needsPersonCommand: 'ai6 pools add-login claude-team beta --handler claude --replace',
            lastResult: 'failed: refused as expired',
            failures: 3,
          ),
        ),
      ];
    }
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before viewing account pools.');
    }
    final response = await _client.get(
      apiOrigin.resolve(
        '/v1/user/operations/${Uri.encodeComponent(operationId)}/pools',
      ),
      headers: {'authorization': 'Bearer $token'},
    );
    if (response.statusCode != 200) {
      throw _readRefused(response.statusCode, 'the account pools');
    }
    final board = jsonDecode(response.body) as Map<String, dynamic>;
    return [
      for (final account in board['accounts'] as List<dynamic>)
        PoolAccountSummary.fromJson(account as Map<String, dynamic>),
    ];
  }

  /// The pool accounts Moneypenny's routes draw from, which no Operation does (`config.read`
  /// on her own configuration); a refusal is a [ReadForbidden].
  Future<List<PoolAccountSummary>> loadAssistantPools() async {
    if (demo) {
      return [
        PoolAccountSummary(
          pool: 'grok-free',
          account: 'free',
          handler: 'acp',
          kind: 'harness-login',
          active: [],
          windows: [QuotaWindowSummary(name: 'tokens', usedPermille: 910)],
          limitedUntil: _demoNow() + 10800,
          tokensToday: 540_000,
        ),
      ];
    }
    final response = await _userRequest('GET', '/v1/user/assistant/pools');
    if (response.statusCode != 200) {
      throw _readRefused(response.statusCode, 'her account pools');
    }
    final board = jsonDecode(response.body) as Map<String, dynamic>;
    return [
      for (final account in board['accounts'] as List<dynamic>)
        PoolAccountSummary.fromJson(account as Map<String, dynamic>),
    ];
  }
}
