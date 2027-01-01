// Stations: pairing, repair, settings, the people lookup and the audit.
part of '../main.dart';

// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member

extension MissionBoardBoardStations on MissionBoard {
  Uri _pairingUri(String tail, String stationId) {
    final base = apiOrigin.resolve('/v1/user/stations/pairing$tail');
    return base.replace(
      queryParameters: {...base.queryParameters, 'station': stationId},
    );
  }

  String _pairingErrorMessage(http.Response response, String fallback) {
    try {
      final decoded = jsonDecode(response.body);
      if (decoded is Map<String, dynamic> && decoded['error'] is String) {
        return decoded['error'] as String;
      }
    } catch (_) {}
    return '$fallback (HTTP ${response.statusCode}).';
  }

  Future<StationPairingStatus> loadStationPairing(String stationId) async {
    if (demo) {
      return StationPairingStatus(
        stationId: stationId,
        listening: true,
        peerId: 'sha256:demo000000000000000000000000000000000000000000000000000000000000',
        listen: '127.0.0.1:7443',
        options: const StationPairingOptions(
          invitation: true,
          device: true,
          pin: false,
          pinAttempts: 1,
        ),
      );
    }
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before viewing Station pairing.');
    }
    final response = await _client.get(
      _pairingUri('', stationId),
      headers: {'authorization': 'Bearer $token'},
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        _pairingErrorMessage(response, 'The gateway refused pairing status.'),
      );
    }
    return StationPairingStatus.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  Future<StationPairingInvitation> createPairingInvitation(
    String stationId, {
    int uses = 1,
    String validFor = '1h',
    String? label,
  }) async {
    if (demo) {
      return StationPairingInvitation(
        stationId: stationId,
        id: 'demo-inv',
        link: 'ai6-join:sha256:demo/SECRET@127.0.0.1:7443',
        uses: uses,
        validFor: validFor,
        expires: _demoNow() + 3600,
      );
    }
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before minting an invitation.');
    }
    final response = await _client.post(
      _pairingUri('/invite', stationId),
      headers: {
        'authorization': 'Bearer $token',
        'content-type': 'application/json',
      },
      body: jsonEncode({
        'station_id': stationId,
        'uses': uses,
        'valid_for': validFor,
        if (label != null && label.isNotEmpty) 'label': label,
      }),
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        _pairingErrorMessage(response, 'The gateway refused the invitation.'),
      );
    }
    return StationPairingInvitation.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  Future<StationPairingPin> showPairingPin(String stationId) async {
    if (demo) {
      throw StateError('PIN pairing is disabled in preview.');
    }
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before showing a pairing PIN.');
    }
    final response = await _client.post(
      _pairingUri('/pin', stationId),
      headers: {'authorization': 'Bearer $token'},
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        _pairingErrorMessage(response, 'Could not show a pairing PIN.'),
      );
    }
    return StationPairingPin.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  Future<void> clearPairingPin(String stationId) async {
    if (demo) return;
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before withdrawing a pairing PIN.');
    }
    final response = await _client.delete(
      _pairingUri('/pin', stationId),
      headers: {'authorization': 'Bearer $token'},
    );
    if (response.statusCode != 204 && response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        _pairingErrorMessage(response, 'Could not withdraw the pairing PIN.'),
      );
    }
  }

  Future<void> submitPairingPin(
    String stationId,
    String pin, {
    int? slot,
  }) async {
    if (demo) {
      throw StateError('PIN pairing is disabled in preview.');
    }
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before submitting a pairing PIN.');
    }
    final response = await _client.post(
      _pairingUri('/submit', stationId),
      headers: {
        'authorization': 'Bearer $token',
        'content-type': 'application/json',
      },
      body: jsonEncode({'station_id': stationId, 'slot': ?slot, 'pin': pin}),
    );
    if (response.statusCode < 200 || response.statusCode >= 300) {
      throw GatewayRefused(
        response.statusCode,
        _pairingErrorMessage(response, 'The pairing PIN was refused.'),
      );
    }
  }

  Future<StationPairingDevice> inspectPairingDevice(
    String stationId,
    String code,
  ) async {
    if (demo) {
      return StationPairingDevice(
        stationId: stationId,
        id: 'sha256:demo-joiner',
        source: '10.0.0.5:51234',
        label: 'demo worker',
        expires: _demoNow() + 300,
      );
    }
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before inspecting a pending Station.');
    }
    final response = await _client.post(
      _pairingUri('/devices/inspect', stationId),
      headers: {
        'authorization': 'Bearer $token',
        'content-type': 'application/json',
      },
      body: jsonEncode({'code': code}),
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        _pairingErrorMessage(response, 'No waiting Station matches that code.'),
      );
    }
    return StationPairingDevice.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  Future<StationPairingDevice> decidePairingDevice(
    String stationId,
    String code, {
    required bool approve,
    String? expectedPeerId,
  }) async {
    if (approve && (expectedPeerId == null || expectedPeerId.isEmpty)) {
      throw StateError('Inspect the device code before approving it.');
    }
    if (demo) {
      return StationPairingDevice(
        stationId: stationId,
        id: expectedPeerId ?? 'sha256:demo-joiner',
        source: '10.0.0.5:51234',
        label: 'demo worker',
        expires: _demoNow() + 300,
      );
    }
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before deciding a pending Station.');
    }
    final verb = approve ? 'approve' : 'deny';
    final response = await _client.post(
      _pairingUri('/devices/$verb', stationId),
      headers: {
        'authorization': 'Bearer $token',
        'content-type': 'application/json',
      },
      body: jsonEncode({
        'code': code,
        if (approve) 'expected_peer_id': expectedPeerId,
      }),
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        _pairingErrorMessage(
          response,
          'Could not ${approve ? 'approve' : 'deny'} that Station.',
        ),
      );
    }
    return StationPairingDevice.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  Uri _hostUri(String stationId, String tail) => apiOrigin.resolve(
    '/v1/user/stations/${Uri.encodeComponent(stationId)}/host$tail',
  );

  /// Turns [stationId] off for [time], or until it is turned on.
  Future<void> turnStationOff(
    String stationId, {
    required String reason,
    Duration? time,
  }) =>
      _turnStation(stationId, {'reason': reason, 'seconds': ?time?.inSeconds});

  Future<void> turnStationOn(String stationId) => _turnStation(stationId, null);

  Future<void> _turnStation(String stationId, Map<String, Object?>? off) async {
    final token = accessToken;
    if (demo || token == null) {
      throw StateError('Sign in before turning a Station off or on.');
    }
    final request =
        http.Request(
            off == null ? 'DELETE' : 'PUT',
            apiOrigin.resolve(
              '/v1/user/stations/${Uri.encodeComponent(stationId)}/stopped',
            ),
          )
          ..headers['authorization'] = 'Bearer $token'
          ..headers['content-type'] = 'application/json'
          ..body = off == null ? '' : jsonEncode(off);
    final response = await http.Response.fromStream(
      await _client.send(request),
    );
    // One that is on already is what was asked for.
    if (response.statusCode == 200 ||
        off == null && response.statusCode == 404) {
      return;
    }
    final said = response.body.trim();
    throw GatewayRefused(
      response.statusCode,
      _pairingErrorMessage(
        response,
        said.isEmpty || said.startsWith('{')
            ? 'The gateway refused that'
            : said,
      ),
    );
  }

  /// Asks Headquarters to ask [stationId]'s host: [what] is `status`, `logs` or `repair`. The
  /// answer is what the host did, the request a person decides when the repair profile holds the
  /// verb, or the profile's refusal.
  Future<StationHostOutcome> askStationHost(
    String stationId,
    String what, {
    Map<String, Object?>? body,
  }) async {
    if (demo) return StationHostOutcome.demo(stationId, what);
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before asking a Station host.');
    }
    final response = await _client.post(
      _hostUri(stationId, '/$what'),
      headers: {
        'authorization': 'Bearer $token',
        'content-type': 'application/json',
      },
      body: body == null ? null : jsonEncode(body),
    );
    Object? decoded;
    try {
      decoded = jsonDecode(response.body);
    } catch (_) {}
    if (decoded is Map<String, dynamic> && decoded['outcome'] is String) {
      return StationHostOutcome.fromJson(decoded);
    }
    throw GatewayRefused(
      response.statusCode,
      _pairingErrorMessage(response, 'The gateway refused that.'),
    );
  }

  Future<List<StationRepairRequest>> loadStationRepairRequests(
    String stationId,
  ) async {
    if (demo) return StationRepairRequest.demo(stationId);
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before viewing repair requests.');
    }
    final response = await _client.get(
      _hostUri(stationId, '/requests'),
      headers: {'authorization': 'Bearer $token'},
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        _pairingErrorMessage(response, 'The gateway refused the requests.'),
      );
    }
    final json = jsonDecode(response.body) as Map<String, dynamic>;
    return [
      for (final item in (json['requests'] as List<dynamic>? ?? const []))
        StationRepairRequest.fromJson(item as Map<String, dynamic>),
    ];
  }

  Future<StationRepairRequest> decideStationRepair(
    String stationId,
    String requestId, {
    required bool approve,
    String? note,
  }) async {
    if (demo) {
      return StationRepairRequest.demo(stationId).first.decided(approve);
    }
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before deciding a repair.');
    }
    final response = await _client.post(
      _hostUri(stationId, '/requests/${Uri.encodeComponent(requestId)}/decide'),
      headers: {
        'authorization': 'Bearer $token',
        'content-type': 'application/json',
      },
      body: jsonEncode({
        'approve': approve,
        if (note != null && note.isNotEmpty) 'note': note,
      }),
    );
    if (response.statusCode != 200) {
      throw GatewayRefused(
        response.statusCode,
        _pairingErrorMessage(response, 'The gateway refused the decision.'),
      );
    }
    return StationRepairRequest.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  Future<StationSettingsSummary> loadStationSettings(String stationId) async {
    if (demo) {
      return StationSettingsSummary(
        stationId: stationId,
        maxConcurrentMissions: 4,
        configured: false,
        executionEnabled: true,
      );
    }
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before viewing Station settings.');
    }
    final response = await _client.get(
      apiOrigin.resolve('/v1/user/stations/$stationId/settings'),
      headers: {'authorization': 'Bearer $token'},
    );
    if (response.statusCode != 200) {
      throw StateError('The gateway refused Station settings.');
    }
    return StationSettingsSummary.fromJson(
      jsonDecode(response.body) as Map<String, dynamic>,
    );
  }

  /// Sets a Station's Mission capacity and, when given, the free memory (MiB) and CPU
  /// percent past which it takes no new Missions; a limit left out keeps its value.
  Future<void> saveStationSettings(
    String stationId,
    int maxConcurrentMissions, {
    int? minFreeMemoryMb,
    int? maxCpuPercent,
  }) async {
    if (demo) {
      throw StateError('Station settings are unavailable in preview.');
    }
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before changing Station settings.');
    }
    final response = await _client.put(
      apiOrigin.resolve('/v1/user/stations/$stationId/settings'),
      headers: {
        'authorization': 'Bearer $token',
        'content-type': 'application/json',
      },
      body: jsonEncode({
        'max_concurrent_missions': maxConcurrentMissions,
        'min_free_memory_mb': ?minFreeMemoryMb,
        'max_cpu_percent': ?maxCpuPercent,
      }),
    );
    if (response.statusCode != 204) {
      throw StateError('The gateway refused the Station settings update.');
    }
  }

  Future<List<AuditEntrySummary>> loadAudit({int? limit}) async {
    if (demo) {
      return auditEntries;
    }
    final token = accessToken;
    if (token == null) {
      throw StateError('Sign in before viewing the audit log.');
    }
    final epoch = _searchEpoch;
    final response = await _client.get(
      apiOrigin
          .resolve('/v1/user/audit')
          .replace(
            queryParameters: {'limit': '${limit ?? limits.pages.audit}'},
          ),
      headers: {'authorization': 'Bearer $token'},
    );
    if (response.statusCode != 200) {
      throw _readRefused(response.statusCode, 'audit records');
    }
    final records = (jsonDecode(response.body) as List<dynamic>)
        .map(
          (record) =>
              AuditEntrySummary.fromJson(record as Map<String, dynamic>),
        )
        .toList(growable: false);
    // Kept only while the access that read them stands.
    if (!_takes(token) || epoch != _searchEpoch) return records;
    principals.learn([
      for (final record in records)
        if (record.actorName case final name?)
          OoPerson(id: OoPrincipalRef.parse(record.actor).id, label: name),
    ]);
    auditEntries = records;
    notifyListeners();
    return records;
  }
}
